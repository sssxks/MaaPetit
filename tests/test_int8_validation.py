from io import BytesIO
from zipfile import ZipFile

import numpy as np
import pytest

from tools.check_int8 import FISH, boxes, count_boxes, split


def test_calibration_excludes_shared_bytes_and_oversampled_copies():
    with ZipFile(BytesIO(), "w") as data:
        for split_name, stem, content in [
            ("val", "frame", b"val"),
            ("val_corners", "road", b"corner"),
            ("train", "renamed", b"val"),
            ("train", "road", b"corner"),
            ("train", "fish", b"camera"),
            ("train", "fish_os1", b"camera"),
            ("train", "sea", b"sea"),
        ]:
            data.writestr(f"fish_det_v7/images/{split_name}/{stem}.jpg", content)
        selected, held_out = split(data, FISH, 2)
        assert {data.read(p) for p in selected} == {b"sea", b"camera"}
        assert list(held_out) == ["val", "val_corners"]
        with pytest.raises(ValueError, match="only 2"):
            split(data, FISH, 3)


def test_fish_matching_undoes_padding_and_respects_class_and_suppression():
    raw = np.array(
        [
            [320, 192, 64, 36, 0.8, 0.1],
            [320, 192, 64, 36, 0.1, 0.7],
            [160, 102, 64, 36, 0.1, 0.8],
            [480, 192, 64, 36, 0.1, 0.3],
        ],
        dtype=np.float32,
    ).T[None]
    counts = np.zeros((2, 3), np.int64)
    count_boxes(b"0 0.5 0.5 0.1 0.1\n0 0.25 0.25 0.1 0.1", raw, counts)
    assert counts.tolist() == [[1, 0, 1], [0, 1, 0]]
    assert boxes(raw * 0) == []
