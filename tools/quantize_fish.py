# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["onnx==1.18.0", "onnxruntime==1.22.0", "pillow", "numpy"]
# ///
"""Run uv run --no-project tools/quantize_fish.py from the repo root.

Build the desktop decoder first with cargo build --manifest-path src/native/Cargo.toml -p petit-agent.
Supply disjoint sets of full game screenshots for calibration and validation.
"""

import argparse
import copy
import ctypes
import json
from collections import Counter
from pathlib import Path
from time import perf_counter_ns

import numpy as np
import onnx
import onnxruntime as ort
from onnxruntime.quantization import (
    CalibrationDataReader,
    QuantFormat,
    QuantType,
    quantize_static,
)
from onnxruntime.quantization.shape_inference import quant_pre_process
from PIL import Image, ImageOps

SOURCE = Path("resource/model/fish/fish_det.onnx")
FRAMES = Path(".build/riir-android")
OUT = FRAMES / "q8" / "mixed"
BOX_SCORE_FLOOR = np.float32(0.10)


def tensor(path: Path):
    with Image.open(path) as image:
        if image.width < 1280 or image.height < 576:
            raise ValueError(f"Expected a full game screenshot: {path}")
        view = ImageOps.fit(
            image.convert("RGB"), (1280, 720), Image.Resampling.BILINEAR
        )
    pixels = np.asarray(view).reshape(360, 2, 640, 2, 3)
    rgb = (pixels.sum(axis=(1, 3), dtype=np.uint16) + 2) // 4
    data = np.full((1, 3, 384, 640), 114, dtype=np.float32)
    data[0, :, 12:-12] = rgb.transpose(2, 0, 1)
    return {"images": data * np.float32(1 / 255)}


class Screenshots(CalibrationDataReader):
    def __init__(self, paths):
        self.frames = map(tensor, paths)

    def get_next(self):
        return next(self.frames, None)


def spatial_gather(graph, resize, shape):
    """Copy whole channel vectors using one 2-D nearest-neighbour index map."""
    source, target = resize.input[0], resize.output[0]
    (producer,) = (n for n in graph.node if source in n.output)
    (consumer,) = (n for n in graph.node if target in n.input)
    batch, channels, h, w = shape
    if (
        producer.op_type != "DequantizeLinear"
        or consumer.op_type != "QuantizeLinear"
        or list(producer.input[1:]) != list(consumer.input[1:])
        or len(producer.input) != 3
        or not any(
            t.name == producer.input[1] and not t.dims for t in graph.initializer
        )
        or batch != 1
        or min(channels, h, w) <= 0
        or h % 2
        or w % 2
        or any(o.name == target for o in graph.output)
    ):
        raise ValueError(
            f"Expected static 2x resize with identical per-tensor scales: {resize.name}"
        )

    # Repeating a byte and then dequantizing it gives the same value as
    # repeating the float. Keep the preceding DQ if other branches use it.
    def constant(label, values):
        name = f"{resize.name}/{label}"
        graph.initializer.append(
            onnx.numpy_helper.from_array(np.asarray(values, dtype=np.int64), name)
        )
        return name

    nodes = []

    def emit(op, value, *extra, **attrs):
        name = f"{resize.name}/{op}{len(nodes)}"
        nodes.append(
            onnx.helper.make_node(op, [value, *extra], [name], name=name, **attrs)
        )
        return name

    y, x = np.ogrid[:h, :w]
    indices = (y // 2) * (w // 2) + x // 2
    vectors = emit("Transpose", producer.input[0], perm=[0, 2, 3, 1])
    flat = emit("Reshape", vectors, constant("flat", [-1, channels]))
    enlarged = emit("Gather", flat, constant("nearest", indices), axis=0)
    chw = emit("Transpose", enlarged, perm=[2, 0, 1])
    emit("Reshape", chw, constant("shape", shape))
    nodes[-1].output[0] = consumer.output[0]
    return nodes, consumer.output[0]


def replace_resize(model, *, spatial=False):
    """Avoid ORT's slow NHWC nearest resize by repeating rows and columns."""
    removed = set()
    graph = model.graph
    scales = {t.name: t for t in graph.initializer}
    shapes = {
        v.name: [d.dim_value for d in v.type.tensor_type.shape.dim]
        for v in graph.value_info
    }
    nodes = []
    replaced = set()
    for node in graph.node:
        if any(output in replaced for output in node.output):
            continue
        if node.op_type != "Resize":
            nodes.append(node)
            continue
        attrs = {a.name: onnx.helper.get_attribute_value(a) for a in node.attribute}
        if (
            attrs.get("mode") != b"nearest"
            or attrs.get("nearest_mode") != b"floor"
            or attrs.get("coordinate_transformation_mode") != b"asymmetric"
            or not np.array_equal(
                onnx.numpy_helper.to_array(scales[node.input[2]]), [1, 1, 2, 2]
            )
        ):
            raise ValueError(f"Unsupported resize: {node.name}")
        removed.add(node.input[2])
        if spatial:
            ops, output = spatial_gather(graph, node, shapes[node.output[0]])
            nodes.extend(ops)
            replaced.add(output)
            continue
        source = node.input[0]
        for axis in (2, 3):
            name = f"{node.name}/repeat{axis}"
            indices = np.arange(shapes[node.output[0]][axis], dtype=np.int64) // 2
            graph.initializer.append(onnx.numpy_helper.from_array(indices, name))
            target = name + "_out" if axis == 2 else node.output[0]
            nodes.append(
                onnx.helper.make_node(
                    "Gather", [source, name], [target], axis=axis, name=name
                )
            )
            source = target
    del graph.node[:]
    graph.node.extend(nodes)
    used = {name for node in nodes for name in node.input}
    for name in removed - used:
        graph.initializer.remove(scales[name])
    if spatial:
        for info in list(graph.value_info):
            if info.name not in used:
                graph.value_info.remove(info)


def quantize(paths, candidate, *, spatial=False):
    directory = candidate.parent
    directory.mkdir(parents=True, exist_ok=True)
    # Fold the fp16 storage casts into float initializers before QDQ insertion.
    folded = directory / "folded.onnx"
    quant_pre_process(str(SOURCE), str(folded), skip_symbolic_shape=True)
    plain = directory / "plain.onnx"
    # The final concat joins pixel coordinates with class probabilities.
    # Sharing a quantization scale across those ranges erased all detections.
    excluded = [
        n.name
        for n in onnx.load(folded).graph.node
        if "/model.22/" in n.name and n.op_type != "Conv"
    ]
    if not excluded:
        raise ValueError("Unknown fish detection head. Review quantization boundaries.")
    quantize_static(
        str(folded),
        str(plain),
        Screenshots(paths),
        quant_format=QuantFormat.QDQ,
        activation_type=QuantType.QUInt8,
        weight_type=QuantType.QInt8,
        per_channel=True,
        op_types_to_quantize=[
            "Conv",
            "Sigmoid",
            "Mul",
            "Add",
            "Concat",
            "Split",
            "MaxPool",
            "Resize",
        ],
        nodes_to_exclude=excluded,
    )
    model = onnx.load(plain)
    replace_resize(model, spatial=spatial)
    onnx.checker.check_model(model)
    onnx.save(model, candidate)
    print(Counter(n.op_type for n in model.graph.node))


def build_search_model(model):
    """Shrink the moving scan, retaining the original input and decoded coordinates."""
    graph = model.graph
    # The touch adapter accepts x in [195, 1085], y in [90, 410] at most.
    # In the padded 640x384 tensor this fits inside [64,576) x [0,288).
    left, width, height = 64, 512, 288
    w, h = 320, 192
    anchors, strides = [], []
    for stride in (8, 16, 32):
        y, x = np.indices((h // stride, w // stride)).reshape(2, -1)
        # The head decodes xywh in grid units before multiplying by stride.
        anchors.append(np.stack([x + 0.5 + left * w / width / stride, y + 0.5]))
        strides.extend([stride] * len(x))
    count = len(strides)
    constants = {v.name: v for v in graph.initializer}

    def replace(name, data):
        tensor = constants[name]
        dtype = onnx.numpy_helper.to_array(tensor).dtype
        tensor.CopyFrom(onnx.numpy_helper.from_array(np.asarray(data, dtype), name))

    for level, divisor in ((10, 16), (13, 8)):
        base = f"/model.{level}/Resize"
        rows, cols = h // divisor, w // divisor
        y, x = np.indices((rows, cols))
        replace(f"{base}/nearest", (y // 2) * (cols // 2) + x // 2)
        replace(f"{base}/shape", [1, 16 * divisor, rows, cols])
    for index in (12, 13):
        replace(
            f"/model.22/Constant_{index}_output_0",
            np.concatenate(anchors, axis=1)[None],
        )
    replace("/model.22/Constant_15_output_0", [strides])
    replace("/model.22/dfl/Constant_output_0", [1, 4, 16, count])
    replace("/model.22/dfl/Constant_1_output_0", [1, 4, count])

    def constant(name, data, dtype=np.int64):
        graph.initializer.append(
            onnx.numpy_helper.from_array(np.asarray(data, dtype), name)
        )
        return name

    node = onnx.helper.make_node
    crop = node(
        "Slice",
        [
            "images",
            constant("top", [0, left]),
            constant("end", [height, left + width]),
            constant("axes", [2, 3]),
        ],
        ["crop"],
    )
    resize = node(
        "Resize",
        ["crop", "", "", constant("size", [1, 3, h, w])],
        ["sample"],
        mode="linear",
        coordinate_transformation_mode="half_pixel",
    )
    (reader,) = (n for n in graph.node if "images" in n.input)
    join = graph.node[-1]
    if (
        reader.input[0] != "images"
        or join.name != "/model.22/Concat_3"
        or join.output[0] != "output0"
    ):
        raise ValueError("Expected the spatial INT8 fish detector")
    reader.input[0] = "sample"
    join.output[0] = "small"
    ratio = np.array([width / w, height / h, width / w, height / h, 1, 1]).reshape(
        1, 6, 1
    )
    scale = node("Mul", ["small", constant("ratio", ratio, np.float32)], ["scaled"])
    # Keep the C decoder ABI. Padded anchors have zero confidence.
    pad = node(
        "Pad", ["scaled", constant("pad", [0, 0, 0, 0, 0, 5040 - count])], ["output0"]
    )
    graph.node.insert(0, resize)
    graph.node.insert(0, crop)
    graph.node.extend([scale, pad])
    del graph.value_info[:]
    onnx.checker.check_model(model, full_check=True)


def skip_empty_boxes(model):
    """Preserve scores. Below 0.10 no supported coastal decoder uses coordinates."""
    graph = model.graph
    join = graph.node[-1]
    if join.name != "/model.22/Concat_3" or join.op_type != "Concat":
        raise ValueError("Expected the fish head's final box and score concatenation")
    boxes, scores = join.input

    def dependencies(output):
        required = {output}
        for node in reversed(graph.node):
            if required.intersection(node.output):
                required.update(node.input)
        return required

    private = dependencies(boxes) - dependencies(scores)
    shared = []
    regression = []
    for node in list(graph.node)[:-1]:
        if private.intersection(node.output):
            regression.append(node)
        else:
            shared.append(node)

    # Keep DQ next to each regression tower's first Conv. Crossing the If
    # boundary with floats instead prevents ORT from fusing those three QDQs.
    producers = {output: node for node in shared for output in node.output}
    inputs = []
    for node in regression:
        if node.op_type != "Conv" or node.input[0] not in producers:
            continue
        dq = copy.deepcopy(producers[node.input[0]])
        if dq.op_type != "DequantizeLinear":
            raise ValueError("Expected quantized pyramid features")
        dq.name += "_boxes"
        dq.output[0] += "_boxes"
        node.input[0] = dq.output[0]
        inputs.insert(0, dq)
    if len(inputs) != 3:
        raise ValueError("Expected three regression towers")

    h = onnx.helper
    shape = [1, 4, 5040]

    def output(name):
        return h.make_tensor_value_info(name, onnx.TensorProto.FLOAT, shape)

    full = h.make_graph(inputs + regression, "detect_boxes", [], [output(boxes)])
    zeros = onnx.numpy_helper.from_array(np.zeros(shape, np.float32))
    empty = h.make_graph(
        [h.make_node("Constant", [], ["none"], value=zeros)],
        "empty",
        [],
        [output("none")],
    )
    graph.initializer.append(
        onnx.numpy_helper.from_array(np.asarray(BOX_SCORE_FLOOR), "floor")
    )
    join.input[0] = "coordinates"
    shared.extend(
        [
            h.make_node("ReduceMax", [scores], ["best"], keepdims=0),
            h.make_node("GreaterOrEqual", ["best", "floor"], ["found"]),
            h.make_node(
                "If", ["found"], ["coordinates"], then_branch=full, else_branch=empty
            ),
            join,
        ]
    )
    del graph.node[:]
    graph.node.extend(shared)
    onnx.checker.check_model(model)


def session(model, threads, profile_dir=None):
    options = ort.SessionOptions()
    options.intra_op_num_threads = threads
    options.inter_op_num_threads = 1
    options.add_session_config_entry("session.intra_op.allow_spinning", "0")
    if profile_dir is not None:
        options.enable_profiling = True
        options.profile_file_prefix = str(
            profile_dir / ("candidate" if model.parent == profile_dir else "baseline")
        )
    return ort.InferenceSession(str(model), options, providers=["CPUExecutionProvider"])


def profile_ops(model, threads, frames, profile_dir):
    runtime = session(model, threads, profile_dir)
    for frame in frames:
        runtime.run(None, frame)
    trace = Path(runtime.end_profiling())
    duration = Counter()
    counts = Counter()
    for event in json.loads(trace.read_bytes()):
        if event["cat"] == "Node" and event["name"].endswith("_kernel_time"):
            op = event["args"]["op_name"]
            duration[op] += event["dur"]
            counts[op] += 1
    print(trace)
    for op, us in duration.most_common():
        print(
            f"{op:24} {counts[op] / len(frames):4.0f}/frame {us / len(frames):7.1f} us {us / duration.total():6.2%}"
        )


def benchmark(threads, frames, candidate, baseline=SOURCE):
    models = (baseline, candidate)
    runtimes = [session(m, threads) for m in models]
    samples = [[], []]
    for i in range(12):
        for j, frame in enumerate(frames):
            for k in (0, 1) if (i + j) % 2 else (1, 0):
                start = perf_counter_ns()
                runtimes[k].run(None, frame)
                elapsed = perf_counter_ns() - start
                if i >= 2:
                    samples[k].append(elapsed / 1e6)
    for model, times in zip(models, samples):
        print(
            model,
            model.stat().st_size,
            "bytes",
            len(times),
            "runs p50/p95 ms",
            np.percentile(times, [50, 95]),
        )
        profile_ops(model, threads, frames, candidate.parent)


def compare_boxes(original, candidate):
    """Greedy one-to-one IoU matching, independent of class and selection order."""
    matches = []
    for i, (x, y, w, h, *_) in enumerate(original):
        for j, (a, b, c, d, *_) in enumerate(candidate):
            overlap = max(0, min(x + w, a + c) - max(x, a)) * max(
                0, min(y + h, b + d) - max(y, b)
            )
            union = w * h + c * d - overlap
            if union > 0 and overlap >= 0.5 * union:
                matches.append((overlap / union, i, j))
    missing = set(range(len(original)))
    extra = set(range(len(candidate)))
    flips = []
    for _, i, j in sorted(matches, reverse=True):
        if i not in missing or j not in extra:
            continue
        missing.remove(i)
        extra.remove(j)
        if original[i][5] != candidate[j][5]:
            flips.append((i, j))
    return {
        "original_only": sorted(missing),
        "candidate_only": sorted(extra),
        "class_changes": flips,
    }


def decisions(
    dll,
    threads,
    calibration,
    validation,
    candidate,
    *,
    reference=None,
    gated=False,
    baseline=SOURCE,
):
    # Use the same NMS, score gates and nearest-first order as CoastalModels.
    decode = ctypes.CDLL(str(dll.resolve())).maapetit_fish_boxes_v1
    array = np.ctypeslib.ndpointer(dtype=np.float32, flags="C_CONTIGUOUS")
    decode.argtypes = [array, ctypes.c_uint32, array, ctypes.c_uint32]
    decode.restype = ctypes.c_int32
    boxes = np.empty((5040, 6), np.float32)
    runtimes = [session(m, threads) for m in (baseline, candidate)]
    plain = session(reference, threads) if reference else None
    report = {}
    for split, images in (("validation", validation), ("calibration", calibration)):
        differences = Counter()
        for path in images:
            frame = tensor(path)
            rows = []
            for runtime in runtimes:
                output = runtime.run(None, frame)[0]
                if output.shape != (1, 6, 5040) or not np.isfinite(output).all():
                    raise ValueError(f"Invalid fish output on {path}")
                count = decode(output, output.size, boxes, len(boxes))
                if not 0 <= count <= len(boxes):
                    raise ValueError(f"Decode failed on {path}")
                rows.append(boxes[:count].tolist())
            if plain is not None:
                expected = plain.run(None, frame)[0]
                if gated and expected[:, 4:].max() < BOX_SCORE_FLOOR:
                    expected[:, :4] = 0
                np.testing.assert_array_equal(expected, output, err_msg=str(path))
            comparison = compare_boxes(*rows)
            differences.update({key: len(value) for key, value in comparison.items()})
            report[str(path)] = {
                "split": split,
                "original": rows[0],
                "int8": rows[1],
                **comparison,
            }
        print(split, len(images), "frames", dict(differences))
    (candidate.parent / "decisions.json").write_text(
        json.dumps(report, indent=2), encoding="utf8"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--calibration", type=Path, nargs="+", required=True)
    parser.add_argument("--validation", type=Path, nargs="+", required=True)
    parser.add_argument(
        "--dll", type=Path, default=Path("src/native/target/debug/petit_agent.dll")
    )
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument(
        "--spatial-gather",
        action="store_true",
        help="Experiment with a single spatial gather in the quantized domain",
    )
    parser.add_argument(
        "--reuse", action="store_true", help="Evaluate the existing candidate"
    )
    parser.add_argument(
        "--skip-empty-boxes",
        action="store_true",
        help="Build a separate CPU experiment from an existing INT8 candidate. Skip regression below score 0.10.",
    )
    parser.add_argument(
        "--search",
        action="store_true",
        help="Build a mobile patrol search model from the existing spatial INT8 model",
    )
    args = parser.parse_args()
    if args.search and args.skip_empty_boxes:
        parser.error("Search and conditional regression are separate experiments")
    if {p.resolve() for p in args.calibration} & {p.resolve() for p in args.validation}:
        parser.error("Calibration and validation paths overlap")
    directory = OUT.with_name("spatial") if args.spatial_gather else OUT
    candidate = directory / SOURCE.name
    reference = None
    baseline = SOURCE
    if args.search:
        baseline = OUT.with_name("spatial") / SOURCE.name
        candidate = OUT.with_name("search") / "fish_search.onnx"
        if not args.reuse:
            model = onnx.load(baseline)
            build_search_model(model)
            candidate.parent.mkdir(exist_ok=True)
            onnx.save(model, candidate)
    elif args.skip_empty_boxes:
        reference = candidate
        candidate = directory.with_name(directory.name + "-gated") / SOURCE.name
        if not args.reuse:
            model = onnx.load(reference)
            skip_empty_boxes(model)
            candidate.parent.mkdir(exist_ok=True)
            onnx.save(model, candidate)
    elif not args.reuse:
        quantize(args.calibration, candidate, spatial=args.spatial_gather)
        reference = directory / "plain.onnx"
    decisions(
        args.dll,
        args.threads,
        args.calibration,
        args.validation,
        candidate,
        reference=reference,
        gated=args.skip_empty_boxes,
        baseline=baseline,
    )
    # Bound memory and trace size even for long recordings. Check every frame above.
    sample_indices = np.linspace(
        0, len(args.validation) - 1, min(12, len(args.validation)), dtype=int
    )
    benchmark(
        args.threads,
        [tensor(args.validation[i]) for i in sample_indices],
        candidate,
        reference if args.skip_empty_boxes else baseline,
    )


if __name__ == "__main__":
    main()
