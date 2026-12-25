# /// script
# requires-python = ">=3.12"
# dependencies = ["numpy==1.26.4"]
# ///
"""Pack the two desktop NPZ files for a native client without Python."""
import json
from pathlib import Path
import sys

import numpy as np


def export(source: Path, output: Path) -> None:
    output.mkdir(parents=True, exist_ok=True)
    with np.load(source / "flower_inventory.npz") as flowers, np.load(source / "flower_ui.npz") as ui:
        names = flowers["names"].tolist()
        icons = flowers["icons"]
        digits, labels = ui["digits"], ui["labels"]
        if icons.shape != (len(names) * 2, 32, 32, 3) or icons.dtype != np.uint8:
            raise ValueError("Expected one BGR icon pair per flower")
        if digits.shape != (labels.size, 12, 8) or digits.dtype != np.uint8 or set(labels.tolist()) != set(range(10)):
            raise ValueError("Expected 8×12 glyphs for digits 0–9")
        (output / "names.json").write_text(json.dumps(names, ensure_ascii=False), encoding="utf-8")
        icons.tofile(output / "icons.bgr")
        digits.tofile(output / "digits.raw")
        labels.astype(np.uint8).tofile(output / "labels.raw")


if __name__ == "__main__":
    export(Path(sys.argv[1]), Path(sys.argv[2]))
