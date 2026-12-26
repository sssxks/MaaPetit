# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["onnx==1.18.0", "onnxruntime==1.22.0", "numpy"]
# ///
"""Specialize the Android ORT fish graphs for byte lookup on AArch64."""

import argparse
from copy import deepcopy
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort
from onnx import helper, numpy_helper


def activation_groups(graph):
    """Find both quantized and float SiLU islands with byte input/output."""
    producer = {output: n for n in graph.node for output in n.output}
    for node in graph.node:
        if node.op_type == "QLinearMul":
            sigmoid = producer[node.input[3]]
            if (
                sigmoid.op_type == "QLinearSigmoid"
                and sigmoid.input[0] == node.input[0]
            ):
                yield node.input[0], [sigmoid, node]
        elif node.op_type == "QuantizeLinear":
            mul = producer.get(node.input[0])
            if mul is None or mul.op_type != "Mul":
                continue
            direct, sigmoid = (producer[name] for name in mul.input)
            if sigmoid.op_type != "Sigmoid":
                continue
            other = producer[sigmoid.input[0]]
            if (
                direct.op_type == other.op_type == "DequantizeLinear"
                and direct.input == other.input
            ):
                yield direct.input[0], [direct, other, sigmoid, mul, node]


def tables(model, groups):
    # Run the actual operators for all possible bytes. A real-valued SiLU
    # formula would miss intermediate sigmoid rounding and saturation.
    nodes, outputs, used = [], [], set()
    for source, group in groups:
        for node in group:
            copy = deepcopy(node)
            for i, value in enumerate(copy.input):
                if value == source:
                    copy.input[i] = "bytes"
                else:
                    used.add(value)
            nodes.append(copy)
        outputs.append(group[-1].output[0])
    nodes.append(helper.make_node("Concat", outputs, ["tables"], axis=0))
    graph = helper.make_graph(
        nodes,
        "activations",
        [helper.make_tensor_value_info("bytes", onnx.TensorProto.UINT8, [256])],
        [
            helper.make_tensor_value_info(
                "tables", onnx.TensorProto.UINT8, [len(groups) * 256]
            )
        ],
        [v for v in model.graph.initializer if v.name in used],
    )
    probe = helper.make_model(
        graph, opset_imports=model.opset_import, ir_version=model.ir_version
    )
    session = ort.InferenceSession(
        probe.SerializeToString(), providers=["CPUExecutionProvider"]
    )
    (values,) = session.run(None, {"bytes": np.arange(256, dtype=np.uint8)})
    if not isinstance(values, np.ndarray) or values.dtype != np.uint8:
        raise ValueError("Expected a dense byte tensor for the lookup tables")
    return values.reshape(len(groups), 256)


def fuse(model):
    graph = model.graph
    groups = list(activation_groups(graph))
    if len(groups) != 57 or any(n.domain == "com.microsoft.nchwc" for n in graph.node):
        raise ValueError(
            "Unexpected ORT layout. Use the spatial INT8 graph and ORT 1.22 CPU."
        )
    replacements, removed = {}, set()
    for i, ((source, group), table) in enumerate(
        zip(groups, tables(model, groups), strict=True)
    ):
        name = f"lut{i}"
        graph.initializer.append(numpy_helper.from_array(table, name))
        removed.update(out for n in group for out in n.output)
        output = group[-1].output[0]
        replacements[output] = helper.make_node(
            "Lookup", [source, name], [output], domain="petit", name=name + "op"
        )
    nodes = [
        replacements.get(n.output[0], n)
        for n in graph.node
        if n.output[0] in replacements or n.output[0] not in removed
    ]
    del graph.node[:]
    graph.node.extend(nodes)
    used = {x for node in nodes for x in node.input}
    weights = [w for w in graph.initializer if w.name in used]
    del graph.initializer[:]
    graph.initializer.extend(weights)
    model.opset_import.append(helper.make_opsetid("petit", 1))
    onnx.checker.check_model(model)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "directory",
        type=Path,
        help="Quantization output containing spatial/ and search/",
    )
    args = parser.parse_args()
    out = args.directory / "lookup"
    out.mkdir(exist_ok=True)
    for source in ("spatial/fish_det.onnx", "search/fish_search.onnx"):
        src = args.directory / source
        # Fuse after ORT's layout pass so the custom op does not break NHWC
        # propagation. Keep the unmodified optimized graph for A/B testing.
        opt = ort.SessionOptions()
        opt.optimized_model_filepath = str(out / ("base_" + src.name))
        ort.InferenceSession(str(src), opt, providers=["CPUExecutionProvider"])
        model = onnx.load(opt.optimized_model_filepath)
        fuse(model)
        onnx.save(model, out / src.name)
        print(out / src.name)


if __name__ == "__main__":
    main()
