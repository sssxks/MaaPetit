"""Flower placement vision on Runtime's normalized game frames."""
from __future__ import annotations

from dataclasses import dataclass
from functools import lru_cache

import cv2
import numpy as np

from maapetit._native import (
    BOTTOM_SHADE_Y as BOTTOM_SHADE_Y, Grid as Grid, drop_visible as drop_visible,
    preview_center as preview_center,
)
from maapetit.agent import video_annotations

from maapetit.paths import app_root

DATA = app_root() / "resource" / "data"
FLOWER_TAB_ROI = (25, 536, 495, 610)
MIN_GRID_JUNCTIONS = 9
Point = tuple[int, int]


def _intersections(area):
    # White lines brighten all channels. The weakest channel preserves their
    # contrast on warm soil as well as grass and suppresses colored overlays.
    b, g, r = cv2.split(area)[:3]
    white = cv2.min(cv2.min(b, g), r)
    # Only coarse lines meet in a filled diamond. Thin half-grid lines lack this junction.
    y, x = np.abs(np.indices((15, 15)) - 7)
    cross = (((x+y <= 5) | (x <= 1) | (y <= 1)) * 255).astype(np.uint8)
    score = cv2.matchTemplate(white, cross, cv2.TM_CCOEFF_NORMED)
    peaks = (score > .62) & (score == cv2.dilate(score, np.ones((13, 13), np.uint8)))
    peaks &= white[7:-7, 7:-7] > 68
    row, col = np.nonzero(peaks)
    patches = np.lib.stride_tricks.sliding_window_view(white, (15, 15))[row, col].astype(np.int16)
    # White junctions on pale paving have little contrast in all three channels.
    # Keep the original cutoff on darker ground and still require a filled diamond.
    background = patches[:, 3:-3, 3:-3].min(axis=(1, 2), keepdims=True)
    pale = background >= 120
    lit = patches > background + np.where(pale, 20, 38)
    bright = lit[:, 3:-3, 3:-3]
    filled = bright.sum(axis=(1, 2))
    # A boundary can brighten a whole row without defining a grid. Always
    # include the smaller solid diamonds visible at full zoom-out.
    core = bright[:, 2:7, 2:7].sum(axis=(1, 2))
    keep = (filled >= 49) | ((filled >= 32) & (core >= 22))
    # A thick crossing can fill the core too. Outside the diamond the four
    # arms should narrow to the template's three-pixel line width or less.
    arms = lit[:, [1, -2], 3:-3].sum(axis=(1, 2)) + lit[:, 3:-3, [1, -2]].sum(axis=(1, 2))
    keep &= ~pale.ravel() | (arms <= 4*3)
    return np.column_stack((col, row))[keep] + 7


def _step(deltas, axis, scale):
    along, across = deltas[:, :, axis], deltas[:, :, 1-axis]
    lengths = np.hypot(along, across)
    # The far edge of a zoomed-out 1080p map has 37–38 px between coarse rows.
    ok = (along > 0) & (abs(across) < along*.74) & (lengths > 36*scale) & (lengths < 91)
    nearest = np.argmin(np.where(ok, lengths, np.inf), axis=1)
    vectors = deltas[np.arange(len(deltas)), nearest][ok.any(axis=1)]
    if len(vectors) < 4:
        return None
    return np.median(vectors, axis=0)


def grid_near(frame, cursor: Point, vertical_scale=1.0, horizontal_scale=1.0) -> Grid | None:
    """Fit the local lattice around the pointer, rejecting perspective views and off-grid UI."""
    x, y = cursor
    left, top = max(0, x-210), max(0, y-210)
    area = frame[top:min(y+211, frame.shape[0]), left:x+211]
    if min(area.shape[:2]) < 50:
        return None
    points = _intersections(area) + [left, top]
    if not MIN_GRID_JUNCTIONS <= len(points) <= 150:
        return None
    deltas = points[None, :, :] - points[:, None, :]
    right, down = _step(deltas, 0, horizontal_scale), _step(deltas, 1, vertical_scale)
    if right is None or down is None:
        return None
    basis = np.array([right, down], dtype=float)
    # The preview outline can create a false junction on a half-step right
    # beside the pointer. Use the phase supported by the most intersections.
    steps = np.rint(deltas @ np.linalg.inv(basis))
    matches = np.linalg.norm(steps @ basis - deltas, axis=2) < 5
    anchor = matches.sum(axis=1).argmax()
    offsets, keep = steps[anchor], matches[anchor]
    if keep.sum() < MIN_GRID_JUNCTIONS:
        return None
    fit, _, rank, _ = np.linalg.lstsq(np.column_stack((offsets[keep], np.ones(keep.sum()))),
                                     points[keep], rcond=None)
    if rank < 3:
        return None
    basis = fit[:2]
    u, v = basis / [horizontal_scale, vertical_scale]
    if not (.90 < np.linalg.norm(u)/np.linalg.norm(v) < 1.11 and
            abs(u @ v) < .08*np.linalg.norm(u)*np.linalg.norm(v)):
        return None
    # At a junction all four neighboring centers are valid lattice anchors.
    # Landing on a particular tile is checked separately by its preview box.
    offset = (cursor-fit[2]) @ np.linalg.inv(basis)
    tile = np.floor(offset)+.5
    center = tile @ basis + fit[2]
    # Even the overhead view foreshortens distant rows. Estimate the vertical
    # perspective from the same inliers; small local patches still use the affine fit.
    perspective = 0.
    if np.ptp(offsets[keep, 1]) >= 4:
        warp, _ = cv2.findHomography(offsets[keep] - tile, points[keep])
        if warp is not None and 0 < -warp[2, 1] < .01:
            perspective = float(-warp[2, 1])
    return Grid((round(float(center[0])), round(float(center[1]))),
                (float(basis[0, 0]), float(basis[0, 1])),
                (float(basis[1, 0]), float(basis[1, 1])), perspective)


def camera_moved(before, current) -> bool:
    """Measure ground translation away from the toolbar and the inventory.

    A full-cell pan can leave a valid green outline at exactly the old screen
    position. Use independent ground patches, ignoring the moving preview.
    """
    shifts = []
    for y in (208, 380):
        for x in (220, 430, 640, 850, 1060):
            patch = before[y-60:y+60:2, x-60:x+60:2, 1]
            if patch.std() < 3:
                continue
            area = current[y-136:y+136:2, x-136:x+136:2, 1]
            scores = cv2.matchTemplate(area, patch, cv2.TM_CCOEFF_NORMED)
            _, score, _, (dx, dy) = cv2.minMaxLoc(scores)
            if score > .66:
                shifts.append(((dx-38)*2, (dy-38)*2))
    return len(shifts) >= 3 and bool(np.abs(np.median(shifts, axis=0)).max() >= 4)


@dataclass(frozen=True)
class Stack:
    name: str
    bud: bool
    count: int | None
    center: Point
    card_size: tuple[int, int] = (80, 80)


def _features(tiles):
    # Ignore the quantity overlay, emphasize chroma for the near-identical bud silhouettes.
    f = tiles[:, 3:26, 4:28].astype(np.float32) - np.array([75, 83, 90], np.float32)
    f += 1.2 * (f - f.mean(axis=-1, keepdims=True))
    return f.reshape(len(f), -1)


def _mask(area, low, high):
    return cv2.inRange(area, np.array(low, np.uint8), np.array(high, np.uint8))


def _tab_yellow(area):
    # The underline and disk fade during transitions. Use their channel
    # separation to distinguish faded yellow from bright snow and grass.
    b, g, r = cv2.split(area)
    yellow = _mask(area, (50, 170, 185), (170, 255, 255))
    yellow[(cv2.subtract(g, b) < 60) | (r < g)] = 0
    return yellow


def _rects(mask):
    return sorted(tuple(cv2.boundingRect(c)) for c in
                  cv2.findContours(mask, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)[0])


class FlowerVision:
    def __init__(self, vertical_scale=1., horizontal_scale=1.):
        self.sy = vertical_scale
        self.sx = horizontal_scale
        with np.load(DATA / "flower_ui.npz") as ui:
            self.ui = dict(ui)
        with np.load(DATA / "flower_inventory.npz") as atlas:
            self.names = atlas["names"].tolist()
            self.icons = _features(atlas["icons"])
            self.energy = np.square(self.icons).sum(axis=1)

    def button(self, frame, name: str) -> Point | None:
        # The construction HUD follows the screen edges, independently of map scale.
        if name in ("brush", "moon", "items"):
            # Toolbar icons are full color and change slots when the category or tool changes.
            return self._match(frame[:110, :275], name, frame, (0, 0))
        x1, y1, x2, y2 = {
            "plant": (410, 472, 1100, 590), "flower": FLOWER_TAB_ROI,
            "ten": (1070, 75, 1280-round(70*self.sx), 200), "selector": (1160, 75, 1275, 200),
        }[name]
        roi = frame[y1:y2, x1:x2]
        mask = _mask(roi, (160, 200, 210), (255, 255, 255))
        p = self._match(mask, name, frame, (x1, y1))
        if p is None:
            # Snow can pass the same white mask as the lettering. Match the
            # contrast in the highlights, keeping the blue floor to reject gold.
            gray = cv2.cvtColor(roi, cv2.COLOR_BGR2GRAY)
            highlights = np.where(roi[:, :, 0] >= 160, np.maximum(gray, 190) - 190, 0)
            p = self._match(highlights, name, frame, (x1, y1))
        return (x1+p[0], y1+p[1]) if p else None

    def _match(self, image, name, frame=None, offset=(0, 0)) -> Point | None:
        target = cv2.resize(self.ui[name], None, fx=self.sx, fy=self.sy, interpolation=cv2.INTER_AREA)
        h, w = target.shape[:2]
        if image.shape[0] < h or image.shape[1] < w:
            return None
        _, score, _, (x, y) = cv2.minMaxLoc(cv2.matchTemplate(image, target, cv2.TM_CCOEFF_NORMED))
        if score >= .74:
            video_annotations.publish_frame_boxes(
                frame, ((offset[0] + x, offset[1] + y, w, h),), label=video_annotations.Label.BUTTON, scores=(score,),
            )
            return int(x+w//2), int(y+h//2)
        return None

    def flowers_open(self, frame) -> bool:
        # Only the selected tab has a dark flower. A white flower over warm
        # ground is still a button to click, even when the ground looks yellow.
        x1, y1, x2, y2 = FLOWER_TAB_ROI
        roi = frame[y1:y2, x1:x2]
        yellow = _tab_yellow(roi)
        for x, y, w, h in _rects(yellow):
            if not (39*self.sx <= w <= 56*self.sx and 39*self.sy <= h <= 56*self.sy):
                continue
            if yellow[y:y+h, x:x+w].mean() <= 95:
                continue
            glyph = 255 - cv2.cvtColor(roi[y:y+h, x:x+w], cv2.COLOR_BGR2GRAY)
            if self._match(glyph, "flower", frame, (x1+x, y1+y)):
                return True
        return False

    def menu_stage(self, frame) -> str | None:
        """Recognize construction, Plants and Flowers from their selected controls."""
        plant = self.button(frame, "plant")
        if not plant or not self.button(frame, "selector"):
            return None
        x, y = plant
        # The selected Plants tab is underlined even when a tooltip obscures the flower.
        underline = frame[y+round(14*self.sy):y+round(23*self.sy), x-13:x+13]
        if _tab_yellow(underline).mean() < 65:
            return "items"
        if self.flowers_open(frame):
            return "flowers"
        return "plants" if self.button(frame, "flower") else None

    def selector_open(self, frame, point: Point) -> bool:
        x, y = point
        area = frame[y-10:y+10, x-90:x-10]
        return bool(_mask(area, (50, 185, 212), (158, 255, 255)).mean() > 95)

    def page_progress(self, frame) -> tuple[int, int] | None:
        """Left and right edges of the read-only inventory progress indicator."""
        area = frame[692:715]
        mask = _mask(area, (110, 122, 125), (135, 148, 153))
        # At the right end the UID text can touch the bar. Keep long horizontal runs.
        mask = cv2.morphologyEx(mask, cv2.MORPH_OPEN, np.ones((1, 35), np.uint8))
        bars = [(x, x+w) for x, _, w, h in _rects(mask) if w > 60 and 5 <= h <= 15]
        return max(bars, key=lambda bar: bar[1]-bar[0], default=None)

    def card_shift(self, before, after, direction: int, advance: int, thumb_width: int) -> int | None:
        """Measure the displacement of an identified stack shared by the two pages."""
        # The thumb spans the visible fraction of the inventory. Its track has
        # a 35 px inset on each side. Allow less than half a card for rounding.
        expected = advance * (1280 - 70*self.sx) / thumb_width
        edge = sorted(self.card_boxes(before), reverse=direction > 0)
        current = self.card_boxes(after)
        for source in edge[:3]:
            center = source[0] + source[2]//2
            for target in current:
                shift = (center - (target[0] + target[2]//2))*direction
                if abs(shift-expected) >= source[2]/2:
                    continue
                # Even different buds can have nearly identical silhouettes.
                # The atlas index identifies both flower color and growth stage.
                icon = self._identify(self._card_tile(before, source))
                if icon is not None and icon == self._identify(self._card_tile(after, target)):
                    return shift
        return None

    def _split_card_blob(self, mask, x: int, y: int, w: int, h: int) -> list[tuple[int, int, int, int]]:
        """Recover full cards from a blob merged with ground above the bottom dock."""
        min_w, max_w = 75*self.sx, 83*self.sx
        min_h, max_h = 76*self.sy, 84*self.sy
        expected_h = round(80*self.sy)
        strip = round(28*self.sy)
        dock_card_bot = round(720 - 30*self.sy) - 594
        top_band = max(1, round(6*self.sy))
        lower_top = y + h - strip
        recovered: list[tuple[int, int, int, int]] = []
        for cx, cy, cw, ch in _rects(mask[lower_top:y+h, x:x+w]):
            if not (min_w <= cw <= max_w and ch >= round(20*self.sy)):
                continue
            card_x = x + cx
            card_bot = lower_top + cy + ch
            col = mask[y:card_bot, card_x:card_x+cw] > 0
            ys = np.flatnonzero(col.any(axis=1))
            if not len(ys):
                continue
            card_top = y + int(ys[0])
            card_h = card_bot - card_top
            if card_h > max_h:
                # Trim sparse ground pixels leaking above the card top edge.
                dense = np.flatnonzero(col.sum(axis=1) >= .45*cw)
                if len(dense):
                    card_top = y + int(dense[0])
                    card_h = card_bot - card_top
            if card_h > max_h and w > max_w and abs(card_bot - dock_card_bot) <= 10*self.sy:
                # Uniform ground matching card color fills above the dock;
                # anchor the card height from its clean dock-backed bottom edge.
                card_top = card_bot - expected_h
                card_h = expected_h
            if not (min_h <= card_h <= max_h) or card_top < 0:
                continue
            tile_mask = mask[card_top:card_bot, card_x:card_x+cw] > 0
            if tile_mask.mean() >= .35 and tile_mask[:top_band].sum(axis=1).max() >= .45*cw:
                recovered.append((card_x, card_top + 594, cw, card_h))
        return recovered

    def card_boxes(self, frame, *, highlighted=False) -> list[tuple[int, int, int, int]]:
        """Full cards only, including flowers whose name or count is unreadable."""
        area = frame[594:]
        bounds = ((84, 95, 99), (105, 118, 129)) if highlighted else ((64, 73, 80), (86, 94, 102))
        mask = _mask(area, *bounds)
        # Card plates have a warm taupe tint (R > G > B); reject neutral/cool
        # sand or stone ground that falls inside the raw BGR box.
        b, g, r = area.astype(np.int16).transpose(2, 0, 1)
        mask[(r-g < 3) | (g-b < 3)] = 0
        # A thin horizontal toolbar edge can join adjacent cards after resizing,
        # or slice a single-pixel neutral seam across a card face.
        vertical = np.ones((3, 1), np.uint8)
        mask = cv2.morphologyEx(mask, cv2.MORPH_OPEN, vertical)
        mask = cv2.morphologyEx(mask, cv2.MORPH_CLOSE, vertical)
        min_w, max_w = 75*self.sx, 83*self.sx
        min_h, max_h = 76*self.sy, 84*self.sy
        boxes: list[tuple[int, int, int, int]] = []
        for x, y, w, h in _rects(mask):
            if w < min_w or h < min_h:
                continue
            if w <= max_w and h <= max_h:
                boxes.append((x, y+594, w, h))
            else:
                boxes.extend(self._split_card_blob(mask, x, y, w, h))
        boxes.sort()
        if boxes:
            video_annotations.publish_frame_boxes(
                frame, boxes, label=video_annotations.Label.MARKED if highlighted else video_annotations.Label.FLOWER,
            )
        return boxes

    @staticmethod
    def _card_tile(frame, box):
        x, y, w, h = box
        return cv2.resize(frame[y:y+h, x:x+w], (80, 80), interpolation=cv2.INTER_LINEAR)

    def stacks(self, frame) -> list[Stack]:
        result = []
        self.unidentified_cards = 0
        for box in self.card_boxes(frame):
            tile = self._card_tile(frame, box)
            match = self._identify(tile)
            if match is None:
                self.unidentified_cards += 1
            if match is not None:
                x, y, w, h = box
                result.append(Stack(self.names[match//2], match % 2 == 0,
                                    self._count(tile), (x+w//2, y+h//2), (w, h)))
        return result

    def _identify(self, tile):
        # The artwork is offset by a few pixels inside each card, differently per species.
        crops = [cv2.resize(tile[y:y+69, x:x+69], (32, 32), interpolation=cv2.INTER_AREA)
                 for y in range(2, 10) for x in range(1, 11)]
        candidates = _features(np.stack(crops))
        dot = 2 * (candidates @ self.icons.T)
        score = (dot / (np.square(candidates).sum(1)[:, None] + self.energy)).max(axis=0)
        second, best = np.argsort(score)[-2:]
        if score[best] >= .90 and score[best] - score[second] >= .012:
            return int(best)
        return None

    def _count(self, tile) -> int | None:
        roi = tile[55:73, 34:73]
        mask = _mask(roi, (126, 143, 149), (186, 206, 215))
        boxes = [(x, y, w, h) for x, y, w, h in _rects(mask) if 9 <= h <= 15]
        # A 1 is narrower and can sit half a pixel left of 27 on wide cards (e.g. 31).
        if not boxes or not 26 <= boxes[-1][0]+boxes[-1][2]/2 <= 32:
            return None
        number = 0
        for x, y, w, h in boxes:
            digit = cv2.resize(roi[y:y+h, x:x+w, 1], (8, 12), interpolation=cv2.INTER_AREA)
            errors = np.abs(self.ui["digits"].astype(np.int16) - digit).mean(axis=(1, 2))
            idx = int(errors.argmin())
            other = errors[self.ui["labels"] != self.ui["labels"][idx]]
            if errors[idx] > 22 or other.min() - errors[idx] < 2:
                return None
            number = number * 10 + int(self.ui["labels"][idx])
        return number or None


@lru_cache(maxsize=2)
def vision_for(vertical_scale: float, horizontal_scale: float) -> FlowerVision:
    return FlowerVision(vertical_scale, horizontal_scale)
