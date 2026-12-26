"""Local single-line OCR for visits, visit requests and Star Orders.

Only the model and CTC decoding are shared. Each caller decides what to do
with uncertain characters. Do not log the contents of a line.
"""
from __future__ import annotations

from functools import lru_cache
import os
from pathlib import Path
import threading

import cv2
import numpy as np

from maapetit.agent.img_types import Frame
from maapetit.agent.model_metrics import ColdOnce, run_with_metrics
from maapetit.agent.ort_ctypes import (
    DmlCacheKey, OrtCtypesSession, _dml_enabled, create_ort_session, dml_cache_key,
)


class _CompiledReader:
    def __init__(self, path: Path, model_id: str) -> None:
        from maapetit._native import CompiledModel

        self._model = CompiledModel(path.read_bytes(), threads=2)
        self._id = model_id
        self._cold = ColdOnce()
        self._lock = threading.Lock()

    def tokens(self, blob: Frame, classes: int) -> list[tuple[int, float]]:
        # Replanning, inference and decoding share one reusable arena.
        with self._lock:
            return run_with_metrics(
                self._id, "petit", lambda: self._model.recognize(blob, classes), cold=self._cold.consume(),
            )


type LineModel = OrtCtypesSession | _CompiledReader


def open_reader(folder: Path, model_id: str, selection: DmlCacheKey) -> tuple[LineModel | None, list[str]]:
    keys = ["", *(folder / "keys.txt").read_text(encoding="utf-8-sig").splitlines(), " "]
    compiled = os.environ.get("MAAPETIT_INFER_DIR")
    if compiled and selection is False:
        path = Path(compiled) / "ocr/rec.petit"
        if path.is_file():
            return _CompiledReader(path, model_id), keys
    return create_ort_session(
        (folder / "rec.onnx").read_bytes(), intra_op_threads=2, model_id=model_id,
    ), keys


@lru_cache(maxsize=1)
def local_ocr_session(selection: DmlCacheKey) -> tuple[LineModel | None, list[str]]:
    from maapetit.agent.daily.runtime import RESOURCE

    return open_reader(RESOURCE / "model/ocr", "ocr/rec", selection)


def line_tokens(model: LineModel, classes: int, line: Frame) -> list[tuple[int, float]]:
    width = max(1, round(line.shape[1] * 48 / line.shape[0]))
    image = cv2.resize(line, (width, 48))
    blob = np.zeros((1, 3, 48, max(width, 320)), np.float32)
    if image.ndim == 2:
        blob[0, :, :, :width] = image.astype(np.float32) / 127.5 - 1
    else:
        blob[0, :, :, :width] = image.transpose(2, 0, 1) / 127.5 - 1
    if isinstance(model, _CompiledReader):
        return model.tokens(blob, classes)
    scores = model.run(blob)[0]
    if scores.ndim != 2 or scores.shape[1] != classes:
        return []
    indices = scores.argmax(1)
    return [
        (int(k), float(scores[i, k])) for i, k in enumerate(indices)
        if k and (i == 0 or indices[i - 1] != k)
    ]


def read_line_label(line: Frame) -> str:
    """Require every nonblank character of a local code to be confident."""
    try:
        model, keys = local_ocr_session(dml_cache_key(_dml_enabled()))
        if model is None:
            return ""
        tokens = line_tokens(model, len(keys), line)
    except (OSError, RuntimeError, ValueError):
        return ""
    if not all(score >= .85 for _, score in tokens):
        return ""
    return "".join(keys[k] for k, _ in tokens)
