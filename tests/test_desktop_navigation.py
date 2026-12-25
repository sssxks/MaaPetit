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
