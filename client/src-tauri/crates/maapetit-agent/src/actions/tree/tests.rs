use super::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub(super) struct Replay {
    pub(super) time: Cell<f64>,
    pub(super) frame: Cell<u32>,
    pub(super) events: RefCell<Vec<Value>>,
    pub(super) low: u32,
    pub(super) vitality: u32,
    pub(super) missing: u32,
    pub(super) stop: u32,
    pub(super) prompt: u32,
}
impl Replay {
    fn event(&self, value: Value) {
        self.events.borrow_mut().push(value)
    }
}
impl Host for Replay {
    type Frame = u32;
    fn now(&self) -> f64 {
        self.time.get()
    }
    fn check(&self) -> Result {
        if self.stop > 0 && self.frame.get() >= self.stop {
            Err(Stop::Stopped)
        } else {
            Ok(())
        }
    }
    fn wait(&self, s: f64) -> Result {
        self.check()?;
        self.event(json!((s * 1e6).round() as i64));
        self.time.set(self.now() + s);
        Ok(())
    }
    fn hold(&self, k: &str, s: f64) -> Result {
        self.pressed(k, || self.wait(s))
    }
    fn pressed<T>(&self, k: &str, body: impl FnOnce() -> Result<T>) -> Result<T> {
        self.check()?;
        self.event(json!(format!("+{k}")));
        let r = body();
        self.event(json!(format!("-{k}")));
        r
    }
    fn turn(&self, dx: i32, dy: i32) -> Result {
        self.event(json!([dx, dy]));
        Ok(())
    }
    fn pitch(&self, _: f64) -> Result {
        panic!("unexpected pitch")
    }
    fn capture(&self) -> Option<u32> {
        self.event(json!("cap"));
        let n = self.frame.get() + 1;
        self.frame.set(n);
        (n != self.missing).then_some(n)
    }
    fn log(&self, _: &str) {}
    fn count(&self, n: u32, _: &str) {
        self.event(json!(format!("count{n}")))
    }
    fn axe(&self, _: &u32) -> bool {
        true
    }
    fn equip(&self, _: Option<&u32>) -> Result {
        Ok(())
    }
    fn walking(&self) -> Result {
        self.capture();
        Ok(())
    }
    fn vitality(&self, f: &u32) -> bool {
        *f == self.vitality
    }
    fn low(&self, f: &u32) -> bool {
        *f == self.low
    }
    fn stamina(&self, f: u32, enabled: bool, attempt: Option<u32>) -> Result<(u32, u32)> {
        if attempt.is_some() && !enabled {
            return Err(Stop::NoStamina);
        }
        Ok((f, u32::from(attempt.is_some())))
    }
    fn prompt(&self, _: &u32) -> Prompt {
        match self.prompt {
            1 => Prompt::Other,
            2 => Prompt::Pick,
            _ => Prompt::Pending,
        }
    }
}

#[test]
fn stop_while_swinging_releases_attack_without_interacting() {
    let h = Replay {
        stop: 3,
        ..Replay::default()
    };
    assert_eq!(
        blind::Layout::parse(&json!({})).unwrap().run(&h),
        Err(Stop::Stopped)
    );
    assert_eq!(h.events.borrow().last().unwrap(), "-primary_action");
}

#[test]
fn blind_alternates_facing_and_ends_after_final_pickup() {
    let h = Replay {
        prompt: 2,
        ..Replay::default()
    };
    blind::Layout::parse(&json!({"columns":2,"rows":"1","side":"left"}))
        .unwrap()
        .run(&h)
        .unwrap();
    let events = h.events.into_inner();
    let keys: Vec<_> = events
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|s| s.strip_prefix('+'))
        .collect();
    assert_eq!(
        keys,
        [
            "forward",
            "forward",
            "left",
            "primary_action",
            "interact",
            "interact",
            "forward",
            "forward",
            "left",
            "left",
            "backward",
            "backward",
            "right",
            "primary_action",
            "interact",
            "interact"
        ]
    );
    assert_eq!(events.last().unwrap(), "count2");
}

#[test]
fn disabled_pickup_still_checks_vitality() {
    let h = Replay {
        vitality: 8,
        ..Replay::default()
    };
    assert_eq!(
        blind::Layout::parse(&json!({"auto_pickup":false}))
            .unwrap()
            .run(&h),
        Err(Stop::Vitality)
    );
    assert_eq!(h.frame.get(), 8);
}

#[test]
#[ignore = "requires local Python TREE_ORACLE replay data"]
fn replay_oracle() {
    let path = std::env::var_os("TREE_ORACLE")
        .expect("set TREE_ORACLE to the blind JSON trace in the replay directory");
    type Case = (Value, u32, u32, u32, u32, bool, Vec<Value>);
    let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    for (p, low, vitality, missing, prompt, ok, expected) in cases {
        let h = Replay {
            low,
            vitality,
            missing,
            prompt,
            ..Replay::default()
        };
        let outcome = blind::Layout::parse(&p).unwrap().run(&h);
        assert_eq!(
            matches!(outcome, Ok(()) | Err(Stop::Vitality | Stop::NoStamina)),
            ok,
            "{p}"
        );
        assert_eq!(h.events.into_inner(), expected, "{p}");
    }
}

#[test]
fn packaged_templates_and_task_values_load() {
    let root = crate::test_support::resources().join("image");
    axe::Axe::load(&root).expect("axe wheel and tab");
    food::Food::load(&root.join("exploration")).expect("quick food");
    pickup::Pickup::load(&root.join("exploration")).expect("pickup key and label");
    let cfg = settings(
        &json!({"chop_hold_s":"3.5","auto_pickup":false,"pickup_on_move":true,"auto_eat":false}),
    )
    .unwrap();
    assert!(!cfg.on_move && cfg.chop.pickup.is_none() && !cfg.chop.eat);
    assert!(matches!(cfg.chop.swing, Swing::Held(3.5)));
    assert_eq!(pitch(&json!({"pitch_u":"55"})), 0.55);
    assert_eq!(pitch(&json!({"pitch_up_dy":840})), 0.5);
    assert_eq!(pitch(&json!({"pitch_u":"0"})), 0.);
    assert!(blind::Layout::parse(
        &json!({"rows":4,"columns":"4","spacing":2,"across":5,"bridge":2,"up_ms":240})
    )
    .is_ok());
    assert!(blind::Layout::parse(&json!({"rows":"0"})).is_err());
}

#[test]
#[ignore = "requires a native MaaFramework bundle and MAAPETIT_TEST_RESOURCE"]
fn offline_pipeline_defaults() -> std::result::Result<(), Box<dyn std::error::Error>> {
    crate::test_support::with_tasker(|tasker| {
        let data = tasker
            .resource()
            .unwrap()
            .get_node_data("MaaPetit_TreeChopping")?
            .unwrap();
        let node: Value = serde_json::from_str(&data)?;
        let action = &node["action"]["param"];
        assert_eq!(action["custom_action"], "maapetit.tree_chopping", "{node}");
        let p = &action["custom_action_param"];
        let plan = settings(p)?;
        assert_eq!(option(p, "route_style"), "line");
        assert!(plan.ai && plan.align && plan.chop.eat && !plan.on_move);
        assert_eq!(plan.chop.pickup, Some(1.));
        assert!(matches!(plan.chop.swing, Swing::Held(3.5)));
        Ok(())
    })
}
