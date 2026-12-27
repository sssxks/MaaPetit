use chrono::Timelike;
use serde_json::Value;

#[derive(Clone, Copy)]
pub(super) struct Sun {
    rise: f64,
    set: f64,
    offset: i64,
}
fn hour(v: &Value) -> Option<f64> {
    let h = match v.as_str().map(str::trim) {
        Some(s) if s.contains(':') => {
            let (h, m) = s.split_once(':')?;
            let h = h.trim().parse::<u8>().ok()?;
            let m = m.trim().parse::<u8>().ok()?;
            if m >= 60 {
                return None;
            }
            f64::from(h) + f64::from(m) / 60.
        }
        Some(s) => s.parse().ok()?,
        None => v.as_f64()?,
    };
    (0.0..24.).contains(&h).then_some(h)
}
impl Sun {
    pub(super) fn parse(p: &Value) -> (Self, bool) {
        let config = std::fs::read(crate::data_dir().join("config/mxu-MaaPetit.json"))
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
            .unwrap_or_default();
        let settings = &config["settings"];
        let server = settings["gameServer"]
            .as_str()
            .filter(|&s| matches!(s, "cn" | "asia" | "cht" | "us" | "eu"))
            .or_else(|| {
                settings["aggregatorSource"]
                    .as_str()?
                    .strip_prefix("gameta_")
            });
        let offset = match server {
            Some("us") => -5,
            Some("eu") => 1,
            _ => 8,
        };
        let (a, b) = (&p["sunrise"], &p["sunset"]);
        if let Some((rise, set)) = hour(a)
            .zip(hour(b))
            .filter(|(a, b)| (6.0..=18.).contains(&(b - a)))
        {
            return (Self { rise, set, offset }, true);
        }
        (
            Self {
                rise: 7.,
                set: 16.,
                offset,
            },
            [a, b].iter().all(|v| v.is_null() || v.as_str() == Some("")),
        )
    }
    pub(super) fn now(self) -> Light {
        self.at(
            (f64::from(chrono::Utc::now().num_seconds_from_midnight()) / 3600.
                + self.offset as f64)
                .rem_euclid(24.),
        )
    }
    pub(super) fn at(self, h: f64) -> Light {
        let since = (h - self.set).rem_euclid(24.);
        let h = if (self.rise..=self.set).contains(&h) {
            7. + (h - self.rise) * (9. / (self.set - self.rise))
        } else if since <= 6. {
            16. + since
        } else {
            (7. - (self.rise - h).rem_euclid(24.)).rem_euclid(24.)
        };
        let sun = if h > 6. && h < 17. {
            (std::f64::consts::PI * (h - 6.) / 11.).sin()
        } else {
            0.
        };
        let mut day = [7, 25, 155, 130];
        if sun > 0. {
            let dim = ((0.75 - sun) / 0.75).max(0.);
            day[2] = (155. + 27. * dim).round_ties_even() as u8;
            day[3] = (130. - 30. * dim).round_ties_even() as u8;
            let rows = [
                (16.10, [7., 25., 173., 119.]),
                (16.55, [6., 19., 192., 100.]),
                (16.95, [6., 13., 160., 122.]),
            ];
            if h >= rows[0].0 {
                day = [6, 13, 160, 122];
                for pair in rows.windows(2) {
                    let (a, x) = pair[0];
                    let (b, y) = pair[1];
                    if h <= b {
                        let t = (h - a) / (b - a);
                        day = std::array::from_fn(|i| {
                            (x[i] + (y[i] - x[i]) * t).round_ties_even() as u8
                        });
                        break;
                    }
                }
            }
        }
        Light {
            day,
            brown: (128. + 74. * sun).round_ties_even().max(170.) as u8,
            dusk: (16.5..19.).contains(&h),
            sun,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Light {
    day: [u8; 4],
    brown: u8,
    pub dusk: bool,
    sun: f64,
}

impl Light {
    pub(super) fn soil(self, [h, s, v]: [u8; 3]) -> bool {
        let purple = (112..=158).contains(&h) && s >= 60;
        let sand = (138..=160).contains(&h) && s >= 40;
        ((v <= 90 && s <= 120 || v <= 125 && s <= 50 && !sand) && !purple)
            || (v <= 170 && s >= 60 && (h <= 25 || h >= 165))
            || (v > 170 && v <= self.brown && s >= 150 && (12..=20).contains(&h))
    }
    pub(super) fn candidate(self, [h, s, v]: [u8; 3]) -> bool {
        s <= 70 && (v >= 160 || v >= 125 && h < 96)
            || (96..=116).contains(&h)
                && s <= 185
                && v >= if self.dusk || self.sun == 0. {
                    110
                } else {
                    160
                }
    }
    pub(super) fn sand(
        self,
        [h, s, v]: [u8; 3],
        night: bool,
        soil: Option<(f64, f64)>,
    ) -> (bool, bool) {
        let pale = (96..=175).contains(&v) && (s <= 40 || night && h <= 30 && s <= 70)
            || (75..=104).contains(&h) && s <= 55 && (42..96).contains(&v);
        if night {
            return (pale, pale);
        }
        let [lo, hi, sat, val] = self.day;
        let day = (lo..=hi).contains(&h) && (70..=sat).contains(&s) && v >= val;
        if !self.dusk {
            return (day, day);
        }
        let windowed = (self.sun > 0. && day)
            || pale
            || (6..=12).contains(&h) && (118..=160).contains(&s) && v >= 125
            || (2..=12).contains(&h) && (80..=118).contains(&s) && v >= 80
            || (10..=16).contains(&h) && (65..=118).contains(&s) && v >= 105;
        let pink = (h <= 14 || h >= 165 || s <= 35)
            && (60..=130).contains(&v)
            && soil.is_some_and(|(sat, val)| {
                f64::from(s) <= 0.72 * sat || f64::from(s) <= sat && f64::from(v) >= 1.6 * val
            });
        (windowed || pink, windowed)
    }
}
