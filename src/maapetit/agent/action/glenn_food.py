"""Workbench-only shop scans and verified preselection. Never submit a sale."""

from __future__ import annotations

from concurrent.futures import BrokenExecutor
from contextlib import ExitStack, nullcontext
from dataclasses import asdict
from datetime import UTC, datetime
from typing import Any

from maa.custom_action import CustomAction

from maapetit._native import dish_checks, scan_inventory
from maapetit.agent.client_config import parse_custom_param
from maapetit.agent.client_events import emit_task_progress
from maapetit.agent.daily.runtime import Runtime
from maapetit.agent.file_io import read_json, write_json
from maapetit.agent.frame_stream import frame_stream
from maapetit.agent.glenn_food import (
    Dish,
    ScanCursor,
    Selection,
    Unreadable,
    filter_food,
    grid,
    inspect,
    normalize,
    picker_open,
    require,
    selected,
)
from maapetit.agent.glenn_food_view import ShopView
from maapetit.agent.glenn_sell_vision import GridSlot, is_glenn_sell_screen
from maapetit.agent.image_ocr import OCRWorker, ocr_worker
from maapetit.agent.img_types import Frame
from maapetit.agent.registration import agent_action
from maapetit.agent.runtime_paths import data_directory
from maapetit.agent.stats_accounts import (
    UID_OCR_MIN_SCORE,
    extract_uid_from_texts,
    uncovered_frame,
)
from maapetit.agent.task_control import TaskStopped
from maapetit.paths import app_root


def selection(
    dishes: list[Dish],
    plan: dict[str, list[int]],
    reserve: int = 0,
) -> dict[int, tuple[Dish, set[int]]]:
    if not isinstance(plan, dict) or not plan:
        raise ValueError("请先选择待售料理")
    # PyO3 accepts Python bool as an integer. Reject it before extraction.
    require(
        all(isinstance(row, list) and all(type(i) is int for i in row) for row in plan.values()),
        "逐份选择无效",
    )
    require(type(reserve) is int and reserve >= 0, "储备力气无效")
    stock = [(dish.slot, dish.stamina, len(dish.prices)) for dish in dishes]
    try:
        checks = dish_checks(stock, plan, reserve)
    except (TypeError, OverflowError) as error:
        raise Unreadable("逐份选择无效") from error
    except ValueError as error:
        raise Unreadable(str(error)) from error
    return {dish.slot: (dish, checks[dish.slot]) for dish in dishes if dish.slot in checks}


def report_error(params: dict[str, Any], message: str) -> None:
    # The task callback can arrive before stdout drains. Persist the failure
    # before returning, so the client can always retrieve its explanation.
    path = data_directory(app_root()) / "config" / "glenn-food-error.json"
    write_json(path, {"request": params.get("request"), "error": message}, sync=False)


def _strip_uid(rt: ShopView, frame: Frame) -> str | None:
    hits = rt.ocr(frame=frame[-720:, -1280:], roi=(1120, 695, 160, 25))
    return extract_uid_from_texts(
        h.text for h in sorted(hits, key=lambda h: h.box[0]) if h.score >= UID_OCR_MIN_SCORE
    )


def shop_uid(rt: ShopView, first: Frame) -> str:
    # The larger HUD ROI also catches the sort selector here. Read only the
    # labelled bottom strip, without repairing partial digits from local accounts.
    previous = None
    for attempt in range(3):
        frame = first if attempt == 0 else rt.capture()
        uid = _strip_uid(rt, frame)
        if uid is None and (uncovered := uncovered_frame(rt.runtime)) is not None:
            uid = _strip_uid(rt, rt.arrange(uncovered))
        if uid and uid == previous:
            return uid
        previous = uid
    raise Unreadable("未能确认当前游戏账号，请检查右下角 UID 是否可见")


def run_shop(runtime: Runtime, params: dict[str, Any], prepared: OCRWorker | None = None) -> None:
    root = app_root()
    path = data_directory(root) / "config" / "glenn-food.json"
    token = params.get("scan")
    require(isinstance(token, str) and token, "缺少扫描编号")
    aliases = params.get("names", {})
    recipes = read_json(root / "resource/data/cuisine_recipes.json", [])
    names = {
        normalize(label): item["id"]
        for item in recipes
        for label in [item["name"], *aliases.get(item["id"], [])]
        if isinstance(label, str) and label
    }
    require(names, "未加载菜谱")
    selecting = "sell" in params
    pool = ocr_worker(root / "resource") if prepared is None else nullcontext(prepared)
    with pool as (worker, ready), ExitStack() as stack:
        rt = ShopView(runtime, worker)
        # Maa establishes the actual viewport. Start WGC while the recognition
        # process loads its models, before requesting the second UID sample.
        first = rt.capture()
        rt.controller_viewport = runtime.viewport
        rt.reader = stack.enter_context(frame_stream(runtime.controller, runtime.viewport.stream_size))
        ready.result()
        uid = shop_uid(rt, first)
        del first
        targets = {}
        if selecting:
            previous = read_json(path, {})
            require(previous.get("scan") == token, "扫描已过期")
            require(previous.get("uid") == uid, "游戏账号已变化，请重新扫描")
            targets = selection(
                [Dish(**row) for row in previous["dishes"]],
                params["sell"],
                params.get("reserve", 0),
            )

        dishes, skipped = _scan(rt, params, targets, names)
    runtime.check_stopped()
    if selecting:
        require(len(dishes) == len(targets), "未找到全部待售料理")
        runtime.log(f"已勾选 {len(params['sell'])} 格料理，请在游戏中核对后自行出售")
    else:
        write_json(
            path,
            {
                "scan": token,
                "uid": uid,
                "time": datetime.now(UTC).isoformat(),
                "dishes": dishes,
                "skipped": skipped,
            },
        )
        runtime.log(f"已核对 {len(dishes)} 格料理，跳过 {skipped} 格")


def _scan(
    rt: ShopView,
    params: dict[str, Any],
    targets: dict[int, tuple[Dish, set[int]]],
    names: dict[str, str],
) -> tuple[list[dict[str, Any]], int]:
    selecting = "sell" in params
    cursor = None if selecting else ScanCursor(rt.worker)
    filter_food(rt)

    def progress(slot: int, verified: int) -> None:
        emit_task_progress(params.get("request"), slot, verified)

    def read(index: int, slot: GridSlot, upcoming: GridSlot | None) -> dict[str, Any] | None:
        if cursor:
            cursor.upcoming = upcoming
        operation = cursor if cursor is not None else Selection(rt.worker, *targets[index], upcoming)
        dish = inspect(rt, index, slot, names, operation)
        return asdict(dish) if dish is not None else None

    def recover(slot: GridSlot, error: BaseException) -> bool:
        if not isinstance(error, Unreadable):
            return False
        rt.runtime.check_stopped()
        frame = rt.capture()
        if rt.panel != "shop" or picker_open(frame) or not is_glenn_sell_screen(rt, frame):
            return False
        if cursor:
            cursor.clear(rt)
        return not selected(rt.capture(), slot)

    required = set(targets) if selecting else None
    # The grid needs the same selection to hover over the next eligible
    # slot even when several stacks between the two are fully retained.
    slots = iter(grid(rt, cursor, required))
    try:
        return scan_inventory(slots, required, progress, read, recover)
    except (TaskStopped, Unreadable):
        raise
    except ValueError as error:
        raise Unreadable(str(error)) from error


def register(prepared: OCRWorker | None) -> None:
    @agent_action("maapetit.glenn_food")
    class GlennFoodAction(CustomAction):
        def run(self, context, argv):
            # This standalone workbench task reports its result after all input
            # is verified. The message itself needs no UI settling delays.
            context.override_pipeline({"MaaPetit_Daily_Message": {"pre_delay": 0, "post_delay": 0}})
            runtime = Runtime(context, allow_background=False)
            runtime.capture_during_activation = True
            params = parse_custom_param(argv.custom_action_param)
            try:
                run_shop(runtime, params, prepared)
                return True
            except TaskStopped:
                raise
            except (ValueError, OSError, BrokenExecutor) as error:
                runtime.check_stopped()
                message = f"料理扫描已中止，{error}。请检查待售列表。"
                runtime.log(message, kind="failure")
                report_error(params, message)
                return False
