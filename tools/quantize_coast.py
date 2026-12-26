# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["onnx==1.18.0", "onnxruntime==1.22.0", "pillow", "numpy"]
# ///
import argparse
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort
from onnxruntime.quantization import (
    CalibrationDataReader,
    QuantFormat,
    QuantType,
    quantize_static,
)
from PIL import Image

HERE = Path(".build/riir-android/q8/mixed")
SOURCE = Path("resource/model/coastal/coastal_seg.onnx")
TARGET = HERE / SOURCE.name


def inputs(path):
    with Image.open(path) as image:
        width = image.height * 16 // 9
        if image.width < width:
            raise ValueError(f"Expected a landscape game screenshot: {path}")
        left = (image.width - width) // 2
        view = (
            image.crop((left, 0, left + width, image.height))
            .convert("RGB")
            .resize((1280, 720), Image.Resampling.BILINEAR)
        )
    rows = np.asarray(view).reshape(720, 320, 4, 3).sum(2, dtype=np.float32)
    result = np.zeros((192, 320, 3), np.float32)
    for y in range(192):
        weights = ((4, 4, 4, 3), (1, 4, 4, 4, 2), (2, 4, 4, 4, 1), (3, 4, 4, 4))[y % 4]
        for i, w in enumerate(weights):
            result[y] += rows[y * 15 // 4 + i] * (np.float32(w) / np.float32(60))
    return {
        "images": np.ascontiguousarray((np.rint(result) / 255).transpose(2, 0, 1)[None])
    }


class Reader(CalibrationDataReader):
    def __init__(self, paths):
        self.samples = map(inputs, paths)

    def get_next(self):
        return next(self.samples, None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description="Build the shared coastal segmentation QDQ candidate."
    )
    parser.add_argument("--calibration", type=Path, nargs="+", required=True)
    parser.add_argument("--validation", type=Path, nargs="+", required=True)
    args = parser.parse_args()
    if {p.resolve() for p in args.calibration} & {p.resolve() for p in args.validation}:
        parser.error("Calibration and validation paths overlap")
    HERE.mkdir(parents=True, exist_ok=True)
    options = ort.SessionOptions()
    options.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_BASIC
    folded = HERE / "shore-folded.onnx"
    options.optimized_model_filepath = str(folded)
    original = ort.InferenceSession(
        str(SOURCE), options, providers=["CPUExecutionProvider"]
    )
    candidate = HERE / "candidate.onnx"
    quantize_static(
        folded,
        candidate,
        Reader(args.calibration),
        quant_format=QuantFormat.QDQ,
        activation_type=QuantType.QUInt8,
        weight_type=QuantType.QInt8,
        per_channel=True,
        op_types_to_quantize=["Conv", "Add", "Resize", "Clip", "Relu"],
    )
    model = onnx.load(candidate)
    onnx.checker.check_model(model)
    assert all(n.domain in ("", "ai.onnx") for n in model.graph.node)
    assert sum(n.op_type == "QuantizeLinear" for n in model.graph.node) >= 60
    session = ort.InferenceSession(
        candidate.read_bytes(), providers=["CPUExecutionProvider"]
    )
    for path in args.validation:
        frame = inputs(path)
        (logits,) = session.run(["logits"], frame)
        (baseline,) = original.run(["logits"], frame)
        if not isinstance(logits, np.ndarray) or not isinstance(baseline, np.ndarray):
            raise ValueError(f"Expected dense segmentation tensors on {path}")
        for result in (logits, baseline):
            if result.shape != (1, 3, 192, 320) or not np.isfinite(result).all():
                raise ValueError(f"Invalid segmentation on {path}")
        print(
            path.name,
            "pixel agreement",
            np.mean(logits.argmax(1) == baseline.argmax(1)),
        )
    candidate.replace(TARGET)
    print(TARGET)
