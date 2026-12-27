use serde_json::Value;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Direction {
    Cw,
    Ccw,
}
impl Direction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cw => "cw",
            Self::Ccw => "ccw",
        }
    }
    pub fn sea(self) -> i8 {
        match self {
            Self::Cw => -1,
            Self::Ccw => 1,
        }
    }
}
#[derive(Debug)]
pub(super) struct Options {
    pub limit: u32,
    pub confidence: f64,
    pub rechase: f64,
    pub dir: Option<Direction>,
    pub auto_eat: bool,
    pub record: bool,
    pub debug: bool,
    pub patrol_only: bool,
    pub contour: bool,
    pub continuous: bool,
}
impl Options {
    pub fn parse(params: &Value) -> Option<Self> {
        let field = |key: &str, default: &str| match params.get(key) {
            Some(Value::String(s)) => s.trim().to_ascii_lowercase(),
            Some(v) => v.to_string(),
            None => default.to_owned(),
        };
        let dir = match field("patrol_direction", "auto").as_str() {
            "cw" => Some(Direction::Cw),
            "ccw" => Some(Direction::Ccw),
            "auto" => None,
            _ => return None,
        };
        let limit = field("max_catches", "20").parse().ok()?;
        let confidence = if params.get("confidence").is_some() {
            field("confidence", "").parse::<f64>().ok()?
        } else {
            field("confidence_percent", "25").parse::<f64>().ok()? / 100.
        };
        let rechase = field("rechase_confidence_percent", "18")
            .parse::<u32>()
            .ok()?;
        if !matches!(
            field("target_mode", "all").as_str(),
            "all" | "small" | "lobster" | "langoustine"
        ) || !(1..=999).contains(&limit)
            || !(0.01..=1.).contains(&confidence)
            || !(1..=100).contains(&rechase)
        {
            return None;
        }
        let enabled = |k: &str| params.get(k).is_none_or(|v| v == true);
        let patrol_only = params["patrol_only"] == true;
        Some(Self {
            limit,
            confidence,
            rechase: rechase as f64 / 100.,
            dir,
            auto_eat: !patrol_only && enabled("auto_eat"),
            record: !patrol_only && enabled("record_harvest"),
            debug: params["debug"] == true,
            patrol_only,
            contour: params["contour_patrol"] != false,
            continuous: params["continuous_patrol"] == true,
        })
    }
    pub fn tracking(&self) -> f64 {
        (self.confidence * 0.65).max(0.14)
    }
}
#[cfg(test)]
#[test]
fn pipeline_and_task_cases() {
    const NODE: &str = "MaaPetit_Beachcombing";
    let read = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    let pipeline = read(include_str!(
        "../../../../../../../resource/pipeline/Beachcombing.json"
    ));
    let task = read(include_str!("../../../../../../../tasks/Beachcombing.json"));
    let params = &pipeline[NODE]["custom_action_param"];
    let default = Options::parse(params).unwrap();
    assert_eq!(
        (default.limit, default.confidence, default.rechase),
        (20, 0.25, 0.18)
    );
    assert!(default.record && default.auto_eat && default.contour && !default.debug);
    assert_eq!(task["task"][0]["entry"], NODE);
    assert_eq!(pipeline[NODE]["custom_action"], "maapetit.beachcombing");
    for key in task["task"][0]["option"].as_array().unwrap() {
        let option = &task["option"][key.as_str().unwrap()];
        if let Some(cases) = option["cases"].as_array() {
            for case in cases {
                let overrides = &case["pipeline_override"][NODE]["custom_action_param"];
                let parsed = Options::parse(overrides).unwrap();
                match key.as_str().unwrap() {
                    "Beachcombing_PatrolDirection" => assert_eq!(
                        parsed.dir.map(Direction::name).unwrap_or("auto"),
                        case["name"]
                    ),
                    "Beachcombing_AutoEat" => assert_eq!(parsed.auto_eat, case["name"] == "Yes"),
                    "Beachcombing_RecordHarvest" => {
                        assert_eq!(parsed.record, case["name"] == "Yes")
                    }
                    "Beachcombing_Debug" => assert_eq!(parsed.debug, case["name"] == "Yes"),
                    _ => panic!("unchecked beach option {key}"),
                }
            }
        } else {
            let input = option["inputs"][0]["name"].as_str().unwrap();
            let max = match input {
                "max_catches" => 999,
                "confidence_percent" | "rechase_confidence_percent" => 100,
                _ => panic!("unchecked input {input}"),
            };
            let value = &option["pipeline_override"][NODE]["custom_action_param"][input];
            assert_eq!(value, &format!("{{{input}}}"));
            for n in [0, 1, max, max + 1] {
                assert_eq!(
                    Options::parse(&serde_json::json!({(input):n})).is_some(),
                    (1..=max).contains(&n)
                );
            }
        }
    }
}
