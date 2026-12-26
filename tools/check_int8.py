"""Compile shared models from local release ZIPs and optionally score held-out images.

From the repo root, run
    uv run python tools/check_int8.py ZIP_DIRECTORY --out .build/int8
    uv run --with onnxruntime==1.22.0 python tools/check_int8.py ZIP_DIRECTORY --out .build/int8 --verify

Only verification needs ONNX Runtime. Images and calibration tensors stay in memory.
"""

import argparse
import hashlib
import importlib
import json
import os
import subprocess
import sys
from contextlib import ExitStack
from dataclasses import dataclass
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

import cv2
import numpy as np
import numpy.typing as npt

ROOT = Path(__file__).resolve().parents[1]
NATIVE = ROOT / "src" / "native"
MODELS = ROOT / "resource" / "model"
BIN = NATIVE / "target" / "release"
EXE = ".exe" if sys.platform == "win32" else ""
COMPILER = BIN / f"petitc{EXE}"
RUNNER = BIN / f"petit-run{EXE}"
REFERENCE = BIN / "examples" / f"calibration{EXE}"
Tensor = npt.NDArray[np.float32]
Image = npt.NDArray[np.uint8]
Box = tuple[int, tuple[float, float, float, float]]


@dataclass(frozen=True)
class Case:
    source: str
    release: str
    size: tuple[int, int]
    classes: tuple[str, ...]
    samples: int

    @property
    def detector(self) -> bool:
        return self.release == "fish_det_v7"


FISH = Case("fish/fish_det.onnx", "fish_det_v7", (640, 384), ("fish", "gold"), 96)
INLAND = ("background", "line", "water", "soil")
CASES = {
    "fish_det": FISH,
    "fish_search": FISH,
    "coastal_seg": Case(
        "coastal/coastal_seg.onnx",
        "pier_seg_v9",
        (320, 192),
        ("land", "sea", "pier"),
        64,
    ),
    "inland_seg_v4": Case(
        "inland/inland_seg_v4.onnx", "inland_seg_v6", (320, 192), INLAND[:3], 64
    ),
    "inland_seg_v6": Case(
        "inland/inland_seg_v6.onnx", "inland_seg_v6", (480, 288), INLAND, 64
    ),
    "inland_seg": Case(
        "inland/inland_seg.onnx", "inland_seg_v6", (480, 288), INLAND, 64
    ),
}


def split(
    data: ZipFile, case: Case, count: int
) -> tuple[list[str], dict[str, list[str]]]:
    def images(name: str) -> list[str]:
        prefix = f"{case.release}/images/{name}/"
        return sorted(
            p
            for p in data.namelist()
            if p.startswith(prefix) and p.endswith((".jpg", ".png"))
        )

    validation = {"val": images("val")}
    if corners := images("val_corners"):
        validation["val_corners"] = corners
    if not validation["val"]:
        raise ValueError(f"No validation images for {case.release}")
    # Exclude the validation set and oversampled copies before selecting training images.
    seen = {
        hashlib.sha256(data.read(p)).digest()
        for paths in validation.values()
        for p in paths
    }
    selected = []
    for path in sorted(
        images("train"), key=lambda p: hashlib.sha256(p.encode()).digest()
    ):
        digest = hashlib.sha256(data.read(path)).digest()
        if digest not in seen:
            selected.append(path)
            seen.add(digest)
            if len(selected) == count:
                return selected, validation
    raise ValueError(
        f"{case.release} has only {len(selected)} distinct calibration images"
    )


def decode(data: ZipFile, path: str, flags: int) -> Image:
    image = cv2.imdecode(np.frombuffer(data.read(path), dtype=np.uint8), flags)
    if image is None:
        raise ValueError(f"Invalid image {path}")
    return np.asarray(image, dtype=np.uint8)


def tensor(data: ZipFile, path: str, case: Case) -> Tensor:
    bgr = decode(data, path, cv2.IMREAD_COLOR)
    if case.detector:
        if bgr.shape[:2] != (360, 640):
            raise ValueError(f"Expected a 640x360 game frame in {path}")
        image = cv2.copyMakeBorder(
            bgr, 12, 12, 0, 0, cv2.BORDER_CONSTANT, value=(114, 114, 114)
        )
    else:
        image = cv2.resize(bgr, case.size, interpolation=cv2.INTER_AREA)
    return np.asarray(
        cv2.dnn.blobFromImage(image, 1.0 / 255.0, case.size, swapRB=True), dtype="<f4"
    )


def compile_model(data: ZipFile, case: Case, paths: list[str], artifact: Path) -> None:
    mode = "quantize-search" if artifact.stem == "fish_search" else "quantize"
    command = [COMPILER, mode, MODELS / case.source, "-", artifact]
    with subprocess.Popen(command, stdin=subprocess.PIPE) as child:
        assert child.stdin is not None
        for path in paths:
            child.stdin.write(tensor(data, path, case).tobytes())
    if child.returncode:
        raise subprocess.CalledProcessError(child.returncode, command)


def boxes(raw: Tensor) -> list[Box]:
    # Match class-agnostic NMS and the gold cutoff, before task-specific HUD/water filters.
    rows = raw[0].T
    rows = rows[rows[:, 4:].max(1) > 0.28]
    if not len(rows):
        return []
    x, y, w, h, ordinary, gold = rows.T
    y = y - 12
    x0, y0 = np.clip(x - w / 2, 0, 639), np.clip(y - h / 2, 0, 359)
    x1, y1 = np.clip(x + w / 2, 1, 640), np.clip(y + h / 2, 1, 360)
    rects = np.stack((x0, y0, x1 - x0, y1 - y0), axis=1)
    scores = np.maximum(ordinary, gold)
    keep = cv2.dnn.NMSBoxes(rects.tolist(), scores.tolist(), 0.28, 0.45)
    return [
        (
            int(gold[i] > ordinary[i]),
            (float(x0[i]), float(y0[i]), float(x1[i]), float(y1[i])),
        )
        for i in np.asarray(keep).reshape(-1)
        if ordinary[i] >= gold[i] or float(gold[i]) >= 0.35
    ]


def overlap(a: Box, b: Box) -> float:
    if a[0] != b[0]:
        return 0.0
    x, y, r, s = a[1]
    u, v, p, q = b[1]
    hit = max(0.0, min(r, p) - max(x, u)) * max(0.0, min(s, q) - max(y, v))
    union = (r - x) * (s - y) + (p - u) * (q - v) - hit
    return hit / union if union > 0 else 0.0


Counts = npt.NDArray[np.int64]


def count_boxes(labels: bytes, raw: Tensor, counts: Counts) -> list[int]:
    left: list[Box] = []
    for line in labels.splitlines():
        if line.strip():
            c, x, y, w, h = map(float, line.split())
            left.append(
                (
                    int(c),
                    (
                        (x - w / 2) * 640,
                        (y - h / 2) * 360,
                        (x + w / 2) * 640,
                        (y + h / 2) * 360,
                    ),
                )
            )
    predictions = boxes(raw)
    for box in predictions:
        score, index = max(
            ((overlap(box, ref), i) for i, ref in enumerate(left)), default=(0, 0)
        )
        if score >= 0.50:
            left.pop(index)
            counts[box[0], 0] += 1
        else:
            counts[box[0], 1] += 1
    for c, _ in left:
        counts[c, 2] += 1
    return sorted(c for c, _ in predictions)


def count_pixels(labels: Image, raw: Tensor, counts: Counts) -> None:
    pred = raw[0].argmax(0)
    for c in range(len(counts)):
        guess, truth = pred == c, labels == c
        counts[c] += (
            np.count_nonzero(guess & truth),
            np.count_nonzero(guess & ~truth),
            np.count_nonzero(truth & ~guess),
        )


def results(counts: Counts, case: Case) -> dict[str, object]:
    result: dict[str, object] = {}
    for name, (tp, fp, fn) in zip(case.classes, counts.tolist(), strict=True):
        if case.detector:
            result[name] = {"tp": tp, "fp": fp, "fn": fn}
        else:
            result[name] = tp / (tp + fp + fn) if tp + fp + fn else None
    return result


def predict(
    child: subprocess.Popen[bytes], payload: bytes, shape: tuple[int, ...]
) -> Tensor:
    assert child.stdin is not None and child.stdout is not None
    child.stdin.write(payload)
    child.stdin.flush()
    size = int(np.prod(shape)) * 4
    output = child.stdout.read(size)
    if len(output) != size:
        raise RuntimeError(f"Incomplete prediction from {child.args}")
    return np.frombuffer(output, dtype="<f4").reshape(shape)


def verify(
    data: ZipFile, case: Case, paths: list[str], artifact: Path, threads: int
) -> dict[str, object]:
    ort = importlib.import_module("onnxruntime")

    options = ort.SessionOptions()
    options.intra_op_num_threads = threads
    baseline = ort.InferenceSession(
        (MODELS / case.source).read_bytes(), options, providers=["CPUExecutionProvider"]
    )
    x = baseline.get_inputs()[0].name
    reference = np.zeros((len(case.classes), 3), dtype=np.int64)
    candidate = np.zeros_like(reference)
    command: list[Path | str] = [RUNNER, artifact]
    changed = 0
    total = 0
    # Compare the search detector against the same floating-point crop
    # as well as the full view. Otherwise lost coverage looks like INT8 drift.
    cropped = np.zeros_like(reference)
    crop_changes = 0
    with ExitStack() as stack:

        def launch(cmd: list[Path | str]) -> subprocess.Popen[bytes]:
            return stack.enter_context(
                subprocess.Popen(
                    cmd,
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    env={**os.environ, "PETIT_THREADS": str(threads)},
                )
            )

        child = launch(command)
        search = (
            launch([REFERENCE, MODELS / case.source, "--search"])
            if artifact.stem == "fish_search"
            else None
        )
        for path in paths:
            image = tensor(data, path, case)
            expected = np.asarray(baseline.run(None, {x: image})[0], dtype=np.float32)
            payload = image.tobytes()
            actual = predict(child, payload, expected.shape)
            if not np.isfinite(actual).all() or not np.isfinite(expected).all():
                raise ValueError(f"Invalid prediction for {path}")
            stem = path.rsplit(".", 1)[0]
            if case.detector:
                text = data.read(stem.replace("/images/", "/labels/") + ".txt")
                full_classes = count_boxes(text, expected, reference)
                classes = count_boxes(text, actual, candidate)
                changed += classes != full_classes
                if search is not None:
                    crop = predict(search, payload, expected.shape)
                    if not np.isfinite(crop).all():
                        raise ValueError(f"Invalid search prediction for {path}")
                    crop_changes += count_boxes(text, crop, cropped) != classes
                total += 1
            else:
                mask = decode(
                    data,
                    stem.replace("/images/", "/masks/") + ".png",
                    cv2.IMREAD_GRAYSCALE,
                )
                if case.classes == INLAND[:3]:
                    # v4 predates the dedicated soil class. Its background
                    # includes all pixels other than white lines and water.
                    mask[mask == INLAND.index("soil")] = INLAND.index("background")
                if mask.max() >= len(case.classes):
                    raise ValueError(f"Unexpected mask class in {path}")
                target = np.asarray(
                    cv2.resize(mask, case.size, interpolation=cv2.INTER_NEAREST_EXACT),
                    dtype=np.uint8,
                )
                count_pixels(target, expected, reference)
                count_pixels(target, actual, candidate)
                changed += np.count_nonzero(actual.argmax(1) != expected.argmax(1))
                total += target.size
    for process in (child, search):
        if process is not None and process.returncode:
            raise subprocess.CalledProcessError(process.returncode, process.args)
    report: dict[str, object] = {
        "frames": len(paths),
        "metric": "class-aware IoU >= 0.5" if case.detector else "per-class IoU",
        "full_onnx": results(reference, case),
        "int8": results(candidate, case),
        "class_count_changes" if case.detector else "changed_pixel_fraction": changed
        if case.detector
        else changed / total,
    }
    if search is not None:
        report["search_float"] = results(cropped, case)
        report["search_class_count_changes"] = crop_changes
    return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "directory", type=Path, help="Folder containing dataset release ZIPs"
    )
    parser.add_argument("--out", type=Path, default=ROOT / ".build" / "int8")
    parser.add_argument("--models", choices=list(CASES), nargs="+", default=list(CASES))
    parser.add_argument(
        "--samples",
        type=int,
        help="Override the calibration sample count for each model",
    )
    parser.add_argument("--threads", type=int, default=3)
    parser.add_argument(
        "--verify", action="store_true", help="Score ONNX and INT8 on validation labels"
    )
    args = parser.parse_args()
    if (args.samples is not None and args.samples <= 0) or not 1 <= args.threads <= 32:
        parser.error("Expected positive sample count and 1-32 threads")
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--release",
            "-p",
            "petit-infer",
            "--features",
            "compiler",
            "--bins",
            *(
                ["--example", "calibration"]
                if args.verify and "fish_search" in args.models
                else []
            ),
            "--target-dir",
            BIN.parent,
        ],
        cwd=NATIVE,
        check=True,
    )
    for name in args.models:
        case = CASES[name]
        path = args.directory / f"{case.release}.zip"
        output = args.out / Path(case.source).parent / (name + ".petit")
        output.parent.mkdir(parents=True, exist_ok=True)
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        # A decode or verification error can leave the compiler with a valid
        # prefix of the stream. Keep that partial run out of the model folder.
        with ZipFile(path) as data, TemporaryDirectory(dir=output.parent) as tmp:
            artifact = Path(tmp) / output.name
            train, validation = split(data, case, args.samples or case.samples)
            print(
                f"{name} from {case.release} ({len(train)} calibration frames)",
                flush=True,
            )
            compile_model(data, case, train, artifact)
            report: dict[str, object] = {
                "release": case.release,
                "release_sha256": digest,
                "calibration_frames": len(train),
                "model_sha256": hashlib.sha256(
                    (MODELS / case.source).read_bytes()
                ).hexdigest(),
                "artifact_sha256": hashlib.sha256(artifact.read_bytes()).hexdigest(),
            }
            if args.verify:
                for part, paths in validation.items():
                    report[part] = verify(data, case, paths, artifact, args.threads)
                    print(part, json.dumps(report[part]), flush=True)
            summary = artifact.with_suffix(".json")
            summary.write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")
            artifact.replace(output)
            summary.replace(output.with_suffix(".json"))


if __name__ == "__main__":
    main()
