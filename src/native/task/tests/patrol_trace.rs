//! Civi 3 field trace from the Java-hosted three-cast patrol. Only input
//! transitions were logged. Elapsed rod times restart after the facing swipe,
//! and the last input timestamp is approximated by its dispatch time.
use petit_task::{CastObservation, Command::*, End, Gear, Mode, Request, Run, Scan, Shore};

#[test]
fn three_cast_shoreline_with_two_tension_releases() {
    let mut run = Run::new(Mode::Patrol, 0);
    let mut held = false;
    let mut changed = 0;
    let mut anchor;
    macro_rules! scan {
        ($t:expr, $normal:expr, $d:expr, $fish:expr, $expect:expr) => {{
            let shore = Shore {
                normal: $normal,
                distance: $d,
                pier_offset: None,
            };
            let got = run
                .scan(
                    $t,
                    Scan {
                        gear: Gear::Ready,
                        shore: Some(shore),
                        target: $fish,
                        stalled: false,
                    },
                )
                .unwrap();
            match (got, $expect) {
                (Walk([x, y], false), Walk([a, b], false)) => {
                    assert!((x - a).hypot(y - b) < 0.00001);
                }
                (a, b) => assert_eq!(a, b),
            }
        }};
    }
    macro_rules! rod {
        ($t:expr,$flags:expr,$action:expr) => {{
            let f = $flags;
            let obs = CastObservation {
                ready: f & 1 != 0,
                line_out: false,
                bite: f & 2 != 0,
                reel: f & 4 != 0,
                red: f & 8 != 0,
                fish: f & 16 != 0,
                hit: f & 32 != 0,
            };
            let now = anchor + $t;
            let action = run.frame(now, obs, held, now - changed).unwrap();
            assert_eq!(action, $action);
            if matches!(action, Aim | Hold | Rest | Release | Adjust) {
                held = matches!(action, Aim | Hold | Adjust);
                changed = now;
            }
        }};
    }
    scan!(
        518,
        [-0.14076622, -0.99004287],
        0.13052046,
        Some([0.23359375, 0.28819445]),
        Settle
    );
    scan!(
        1122,
        [-0.13668995, -0.9906139],
        0.13052046,
        Some([0.240625, 0.27986112]),
        Face([0.240625, 0.27986112])
    );
    anchor = 1122 + 960;
    rod!(158, 17, Aim);
    rod!(1607, 16, Adjust);
    rod!(2264, 48, Release);
    rod!(2357, 0, Wait);
    rod!(9123, 2, Hold);
    rod!(11166, 0, Release);
    assert_eq!(run.request(), Request::Evidence);
    assert!(!held);
    assert_eq!(
        run.landed(changed + 2200, Some("鲑鱼".into())),
        Some(Settle)
    );
    scan!(
        17389,
        [-0.09099521, -0.99585134],
        0.10311974,
        None,
        Walk([-0.97878784, 0.27773833], false)
    );
    scan!(
        19853,
        [0.24878585, -0.9685585],
        0.29407486,
        None,
        Walk([-0.82518333, -0.80696553], false)
    );
    scan!(
        22308,
        [0.06856559, -0.99764663],
        0.11646187,
        None,
        Walk([-1.0068449, 0.06527123], false)
    );
    scan!(
        24727,
        [-0.31969413, -0.9475208],
        0.13258253,
        None,
        Walk([-0.9252477, 0.3857078], false)
    );
    scan!(
        27195,
        [-0.36484426, -0.93106854],
        0.13541667,
        None,
        Walk([-0.909786, 0.4191566], false)
    );
    scan!(
        29650,
        [-0.092878595, -0.9956775],
        0.20544879,
        None,
        Walk([-1.0162776, -0.12795784], false)
    );
    scan!(
        32088,
        [0.109590925, -0.9939768],
        0.15380023,
        Some([0.51054686, 0.23888889]),
        Settle
    );
    scan!(
        32754,
        [0.09205025, -0.99575436],
        0.19764234,
        Some([0.51054686, 0.22847222]),
        Face([0.51054686, 0.22847222])
    );
    anchor = 32754 + 960;
    rod!(254, 17, Aim);
    rod!(1673, 16, Adjust);
    rod!(2373, 16, Adjust);
    rod!(3098, 48, Release);
    rod!(3220, 0, Wait);
    rod!(10546, 2, Hold);
    rod!(13357, 12, Rest);
    rod!(13468, 12, Hold);
    rod!(13683, 12, Rest);
    rod!(13783, 12, Hold);
    // Keep the current touch until the second missing wheel confirms landing.
    rod!(15375, 0, Hold);
    rod!(15514, 0, Release);
    assert_eq!(run.request(), Request::Evidence);
    assert!(!held);
    assert_eq!(
        run.landed(changed + 2200, Some("沙丁鱼".into())),
        Some(Settle)
    );
    scan!(
        53472,
        [0.107132144, -0.99424475],
        0.16171016,
        None,
        Walk([-0.98922664, -0.15370317], false)
    );
    scan!(
        55973,
        [0.1684331, -0.98571306],
        0.10724615,
        None,
        Walk([-1.0145177, 1.3902783E-4], false)
    );
    scan!(
        58424,
        [-0.009482137, -0.99995506],
        0.14508738,
        None,
        Walk([-0.99976873, 0.029131774], false)
    );
    scan!(
        60831,
        [0.041261274, -0.9991484],
        0.13052046,
        Some([0.2921875, 0.29097223]),
        Settle
    );
    scan!(
        61526,
        [0.035822257, -0.9993582],
        0.13541667,
        Some([0.29179686, 0.28263888]),
        Face([0.29179686, 0.28263888])
    );
    anchor = 61526 + 960;
    rod!(310, 17, Aim);
    rod!(1747, 16, Adjust);
    rod!(2493, 48, Release);
    rod!(2604, 0, Wait);
    rod!(8138, 2, Hold);
    rod!(10211, 0, Release);
    assert_eq!(run.request(), Request::Evidence);
    assert!(!held);
    assert_eq!(run.landed(changed + 2200, Some("银鲳".into())), Some(Stop));

    let (end, report) = run.summary().unwrap();
    assert_eq!((end, report.attempts, report.bites), (End::Complete, 3, 3));
    assert_eq!(report.catches, ["鲑鱼", "沙丁鱼", "银鲳"]);
}
