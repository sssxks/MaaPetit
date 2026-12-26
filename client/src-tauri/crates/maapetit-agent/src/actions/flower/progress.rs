use super::Result;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, io::ErrorKind, path::Path};
use tempfile::NamedTempFile;

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub(super) enum Request {
    Scan { scan_id: String },
    Place(Params),
}

#[derive(Serialize, Deserialize)]
pub(super) struct Layout {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obstacles: Option<Vec<bool>>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Params {
    #[serde(flatten)]
    pub layout: Layout,
    #[serde(default)]
    pub track: bool,
    #[serde(default)]
    pub restart: bool,
    #[serde(default)]
    pub resume: bool,
    #[serde(default)]
    reserve: HashMap<String, u8>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    layout: Layout,
    confirmed: Vec<usize>,
    pending: Option<usize>,
}

pub(super) struct Progress<'a> {
    pub params: &'a Params,
    pub confirmed: Vec<usize>,
    dir: &'a Path,
}

fn save(dir: &Path, file: &str, value: &impl Serialize) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    serde_json::to_writer(tmp.as_file_mut(), value)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dir.join(file))?;
    Ok(())
}

const PROGRESS: &str = "flower_progress.json";

impl<'a> Progress<'a> {
    pub fn prepare(
        dir: &'a Path,
        params: &'a Params,
        names: &[String],
    ) -> Result<(Self, petit_task::Plan)> {
        #[derive(Serialize)]
        struct Envelope<'a> {
            params: &'a Params,
            names: &'a [String],
            saved: Option<Saved>,
        }
        let saved = if params.track && !params.restart {
            match fs::read(dir.join(PROGRESS)) {
                Ok(data) => Some(
                    serde_json::from_slice(&data)
                        .map_err(|_| "无法读取上次摆放进度，请核对地图。")?,
                ),
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(e) => return Err(format!("无法读取上次摆放进度：{e}")),
            }
        } else {
            None
        };
        let request = serde_json::to_vec(&Envelope {
            params,
            names,
            saved,
        })
        .map_err(|e| e.to_string())?;
        let mut plan = petit_task::prepare_flowers(&request)?;
        let progress = Self {
            params,
            dir,
            confirmed: std::mem::take(&mut plan.confirmed),
        };
        if params.restart {
            progress.save(None)?;
        }
        Ok((progress, plan))
    }

    pub fn save(&self, pending: Option<usize>) -> Result<()> {
        if !self.params.track {
            return Ok(());
        }
        #[derive(Serialize)]
        struct Record<'a> {
            layout: &'a Layout,
            confirmed: &'a [usize],
            pending: Option<usize>,
        }
        let record = Record {
            layout: &self.params.layout,
            confirmed: &self.confirmed,
            pending,
        };
        save(self.dir, PROGRESS, &record).map_err(|e| format!("无法记录摆放进度，请核对地图：{e}"))
    }
}

pub(super) fn scan(dir: &Path, id: &str, counts: &[(&str, u64)], unreadable: usize) -> Result<()> {
    #[derive(Serialize)]
    struct Scan<'a> {
        id: &'a str,
        counts: HashMap<&'a str, u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        unreadable: Option<usize>,
    }
    if counts.is_empty() {
        return Err("没有识别到可靠的花卉数量，未更新看板。".into());
    }
    let record = Scan {
        id,
        counts: counts.iter().copied().collect(),
        unreadable: (unreadable > 0).then_some(unreadable),
    };
    save(dir, "flower_scan.json", &record).map_err(|e| format!("无法保存花卉库存：{e}"))
}

#[test]
fn unknown_drop_prevents_resume_and_invalid_restart_keeps_the_record() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let names = ["红".into()];
    let Request::Place(mut params)=serde_json::from_str(r#"{"mode":"place","track":true,"cells":[null,"红","红"],"obstacles":[false,false,false],"rows":1,"cols":3,"reserve":{"红":2}}"#).unwrap() else {panic!()};
    let (mut progress, plan) = Progress::prepare(dir, &params, &names).unwrap();
    assert_eq!(plan.required[0].1, 4);
    progress.confirmed.push(1);
    progress.save(None).unwrap();
    params.resume = true;
    let (progress, remaining) = Progress::prepare(dir, &params, &names).unwrap();
    assert_eq!(remaining.required[0].1, 3);
    progress.save(Some(2)).unwrap();
    assert!(Progress::prepare(dir, &params, &names)
        .err()
        .unwrap()
        .contains("落位结果未知"));
    params.resume = false;
    params.restart = true;
    params.layout.cols = 10;
    assert!(Progress::prepare(dir, &params, &names).is_err());
    let saved: Saved = serde_json::from_slice(&fs::read(dir.join(PROGRESS)).unwrap()).unwrap();
    assert_eq!(saved.pending, Some(2));
}
