"""Desktop debug overlays and recording annotations for coastal patrol."""

from collections.abc import Sequence

from maapetit.agent import debug_hud, video_annotations
from maapetit.agent.coastal.models import FishShadow


def detections(
    raw: Sequence[FishShadow],
    eligible: Sequence[FishShadow],
    selected: FishShadow | None,
) -> None:
    video_annotations.publish_fish(raw, selected, eligible=eligible)
    if selected is not None:
        video_annotations.publish("path", ())


def _shadow(fish: FishShadow) -> dict[str, object]:
    return {
        "x": int(fish.cx),
        "y": int(fish.cy),
        "dist_px": round(float(fish.dist_to_player), 1),
        "area_px": int(fish.area_px),
        "is_gold": bool(fish.is_gold),
        "source": str(fish.source),
        "retreat_reason": None,
    }


def spotted(
    *, best_fish: FishShadow, confirmations: int, casts: int, catches: int
) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="fish_spotted",
        phase_label="发现鱼影",
        detail=f"候选鱼影 ({int(best_fish.cx)},{int(best_fish.cy)}) 距 {int(best_fish.dist_to_player)}px · 确认 {confirmations}/2",
        cast_no=casts,
        catches=catches,
        clear_timer=True,
        fish_shadow={
            "state": "spotted",
            **_shadow(best_fish),
        },
    )


def verifying(*, best_fish: FishShadow) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="verifying_fish",
        phase_label="鱼影多视角复核",
        detail=f"复核目标 ({int(best_fish.cx)},{int(best_fish.cy)}) 面积 {best_fish.area_px}",
        fish_shadow={"state": "verifying", "retreat_reason": None},
        force=True,
    )


def rejected(*, rejected_verify_count: int) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="retreating",
        phase_label="丢失鱼影回退",
        detail=f"多视角复核未命中（累计 {rejected_verify_count} 次），冷却 0.55s 后继续巡逻",
        fish_shadow={
            "state": "lost",
            "retreat_reason": "多视角复核未命中",
            "cooldown_s": 0.55,
        },
        force=True,
    )


def aiming(*, gold_tag: str, best_fish: FishShadow, casts: int, catches: int) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="aiming",
        phase_label="鱼影捕获 · 闭环瞄准",
        detail=f"锁定{gold_tag}鱼影 ({int(best_fish.cx)},{int(best_fish.cy)}) 面积 {best_fish.area_px}",
        cast_no=casts + 1,
        catches=catches,
        fish_shadow={
            "state": "locked",
            **_shadow(best_fish),
            "cooldown_s": 0.0,
        },
        force=True,
    )


def cancelled(*, cancel_reason_str: str, cd_s: float) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="retreating",
        phase_label="瞄准取消 · 回退重寻",
        detail=f"取消原因: {cancel_reason_str} · 冷却 {cd_s:.1f}s",
        clear_timer=True,
        fish_shadow={
            "state": "retreating",
            "retreat_reason": cancel_reason_str,
            "cooldown_s": cd_s,
        },
        force=True,
    )


def turn_back(
    *, quick_stall_streak: int, turnarounds: int, ocean_side: str, stall_ticks: int
) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="stall_recovery",
        phase_label="巡逻卡路 · 掉头脱困",
        detail=f"触发海岸掉头（连续卡路阶数 {quick_stall_streak}，累计掉头 {turnarounds + 1}）",
        clear_timer=True,
        patrol={
            "ocean_side": ocean_side,
            "sprinting": False,
            "stall_streak": quick_stall_streak,
            "stall_ticks": stall_ticks,
            "recovery": f"硬掉头脱困 (阶数 {quick_stall_streak})",
        },
        force=True,
    )


def lost_after_turn() -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="lost_coast",
        phase_label="丢海重寻海岸",
        detail="掉头后未见海面，执行 360° 寻海/地图返岸",
        patrol={"recovery": "360° 寻海/返岸"},
        force=True,
    )


def smooth_turn(*, label: str, quick_stall_streak: int, ocean_side: str) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="stall_recovery",
        phase_label="巡逻卡路 · 平滑掉头",
        detail=f"{label} · 倒退并平滑掉头（连续卡路阶数 {quick_stall_streak}）",
        clear_timer=True,
        patrol={
            "ocean_side": ocean_side,
            "sprinting": False,
            "stall_streak": quick_stall_streak,
            "recovery": f"平滑掉头 ({label})",
        },
        force=True,
    )


def bypass_pier(*, ahead_px: int, ocean_side: str) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="pier_bypass",
        phase_label="木码头避让绕行",
        detail=f"前方木码头 ({ahead_px // 1000}k px)，主动向内陆绕行",
        clear_timer=True,
        patrol={
            "ocean_side": ocean_side,
            "sprinting": False,
            "recovery": "木码头内陆绕行",
        },
        force=True,
    )


def search_coast(*, ocean_ratio: float) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="lost_coast",
        phase_label="丢海重寻海岸",
        detail="连续 7 帧未见海面，原地 360° 环顾寻岸",
        patrol={
            "ocean_ratio": round(float(ocean_ratio), 3),
            "recovery": "360° 寻海重寻",
        },
        force=True,
    )


def turn_toward_coast(
    *, ocean_ratio: float, lost_coast_ticks: int, ocean_side: str
) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="lost_coast",
        phase_label="偏离海岸 · 转向寻海",
        detail=f"海面占比 {ocean_ratio * 100:.1f}% · 转向寻海 ({lost_coast_ticks}/7)",
        patrol={
            "ocean_side": ocean_side,
            "ocean_ratio": round(float(ocean_ratio), 3),
            "sprinting": False,
            "recovery": f"偏离寻岸 ({lost_coast_ticks}/7)",
        },
    )


def patrolling(
    *,
    cd_remain: float,
    ocean_ratio: float,
    ocean_side: str,
    casts: int,
    catches: int,
    use_contour_2d: bool,
    legacy_steering: bool,
    want_sprint: bool,
    ahead_corridor_ratio: float,
    stall_ticks: int,
    quick_stall_streak: int,
    place_warned: bool,
) -> None:
    if not debug_hud.is_active():
        return
    debug_hud.update_fishing(
        mode="coastal",
        phase="patrolling",
        phase_label="海岸巡逻 · 寻找鱼影",
        detail=(
            f"鱼影冷却 {cd_remain:.1f}s · 海面 {ocean_ratio * 100:.0f}% ({'左海' if ocean_side == 'left' else '右海'})"
            if cd_remain > 0.05
            else f"巡逻寻鱼中 · 海面 {ocean_ratio * 100:.0f}% ({'左海' if ocean_side == 'left' else '右海'})"
        ),
        cast_no=casts,
        catches=catches,
        clear_timer=True,
        patrol={
            "profile": "contour_2d"
            if use_contour_2d
            else ("legacy" if legacy_steering else "standard"),
            "ocean_side": ocean_side,
            "sprinting": bool(want_sprint),
            "ocean_ratio": round(float(ocean_ratio), 3),
            "ahead_water": round(float(ahead_corridor_ratio), 3),
            "stall_ticks": stall_ticks,
            "stall_streak": quick_stall_streak,
            "recovery": f"疑似卡路 ({stall_ticks}/5)"
            if stall_ticks > 0 or place_warned
            else None,
        },
        fish_shadow={
            "state": "cooldown" if cd_remain > 0.05 else "searching",
            "cooldown_s": round(cd_remain, 1),
        },
    )


def inland_detour(
    *, nudge_stages: int, quick_stall_streak: int, ocean_side: str, stall_ticks: int
) -> None:
    debug_hud.update_fishing(
        mode="coastal",
        phase="stall_recovery",
        phase_label="巡逻卡路 · 内陆轻绕",
        detail=f"卡路触发内陆轻绕（最多 {nudge_stages} 阶，连续卡路 {quick_stall_streak}）",
        clear_timer=True,
        patrol={
            "ocean_side": ocean_side,
            "sprinting": False,
            "stall_ticks": stall_ticks,
            "stall_streak": quick_stall_streak,
            "recovery": f"内陆轻绕 (预算 {nudge_stages} 阶)",
        },
        force=True,
    )
