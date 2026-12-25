from maapetit._native import patrol_landmark_progress, patrol_motion_stall


def test_arc_walk_and_wall_slide():
    for dx, yaw in [(-146.0, 60.0), (146.0, -60.0)]:
        arc = (True, 24, 88.0, dx, yaw)
        assert patrol_landmark_progress(arc, 5.0, False, True) == "check"
        assert patrol_landmark_progress(arc, 5.0, True, False) == "warn"
    slide = (True, 24, 5.0, 140.0, 0.0)
    assert patrol_landmark_progress(slide, 2.0, False, False) == "warn"
    assert patrol_landmark_progress(slide, 2.0, False, True) == "turn"


def test_pin_and_speed_boundaries():
    def decide(matched=True, count=20, dy=12.0, dx=-18.0):
        return patrol_landmark_progress((matched, count, dy, dx, 0.0), 2.0, False, False)

    assert decide() == "turn"
    assert decide(matched=False) == "check"
    assert decide(count=19) == "warn"
    assert decide(dx=-18.01) == "warn"
    assert decide(dy=12.01) == "warn"
    assert decide(dy=40.0) == "warn"
    assert decide(dy=40.01) == "check"


def test_motion_requires_five_consecutive_samples_and_respects_piers():
    ticks = 0
    for expected in range(1, 6):
        ticks, turn = patrol_motion_stall(ticks, 1.79, True, False)
        assert (ticks, turn) == (expected, expected == 5)
    assert patrol_motion_stall(4, 1.8, True, False) == (0, False)
    assert patrol_motion_stall(4, 1.8, False, True) == (0, False)
    assert patrol_motion_stall(4, 1.8, False, False) == (5, True)
    assert patrol_motion_stall(4, 2.8, False, False) == (0, False)

def test_shoreline_turn_profiles_and_bay_correction():
    from maapetit._native import patrol_shoreline_turn as turn

    for left, sign in [(True, -1), (False, 1)]:
        # 169 / 2 = 84.5 rounds to even, as in the Python controller.
        assert turn(left, sign * 169, 0) == (sign * 169, True, True, sign * 84)
        assert turn(left, sign * 169, 0, legacy=True) == (sign * 169, False, False, sign * 47)
        bay = dict(front_ocean_ratio=0.58, corridor_ratio=0.35, ahead_x_px=500 - sign * 240, side_x_px=500)
        assert turn(left, 0, 0, **bay) == (-sign * 230, True, False, -sign * 115)
        assert turn(left, 0, 0, legacy=True, **bay) == (0, False, False, 0)


def test_contour_turn_dead_zone_and_pivot_boundary():
    from maapetit._native import patrol_contour_turn as turn

    assert turn(True, 5.5, 0) == (False, False, 0)
    assert turn(True, -55, -16) == (False, False, -195)
    assert turn(True, -55.1, -16) == (True, True, -248)
    assert turn(False, -55.1, -16) == (True, False, -248)


def test_sprint_streak_hysteresis_and_pier_override():
    from maapetit._native import patrol_sprint

    def step(ticks, **options):
        args = dict(ocean_ratio=0.18, corridor_ratio=0.17, running=False, can_run=True, straight_ticks=ticks)
        return patrol_sprint(**(args | options))

    assert step(1, error_px=95) == (2, False)
    assert step(2, error_px=95) == (3, True)
    assert step(10, error_px=95) == (10, True)
    assert step(3, error_px=125, running=True, ocean_ratio=0.14) == (0, True)
    plan = (12, -18, 110)
    assert step(3, contour=plan) == (4, False)
    assert step(4, contour=plan) == (5, True)
    assert step(4, contour=plan, bypassing_pier=True) == (5, False)
    assert step(4, contour=plan, pier_seen=True, always=True) == (0, True)
    assert step(4, contour=plan, can_run=False, always=True) == (0, False)
    assert step(5, contour=(18, 25, 150), running=True) == (0, True)
    assert step(5, contour=(18, 25, 150), running=True, corridor_ratio=0.28) == (0, False)
