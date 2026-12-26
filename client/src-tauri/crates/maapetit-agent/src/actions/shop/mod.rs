mod bulk;
pub(super) use bulk::run as bulk_buy;
mod layout;
mod publish;
mod route;

use super::{
    input::{self, Session},
    message,
    vision::Frame,
};
use chrono::{Local, SecondsFormat};
use maa_framework::{context::Context, custom::ActionArgs};
use maapetit_aggregator::AggregatorState;
use publish::{Catalog, Identity};
use route::{Scan, Step};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, &'static str>;
const FOCUS: &str = "游戏失去焦点或输入中断，已停止商店扫描。";

fn seconds(value: f64) -> Result<Duration> {
    Duration::try_from_secs_f64(value)
        .ok()
        .filter(|t| *t <= Duration::from_secs(600))
        .ok_or("商店步骤时长无效。")
}

fn wait(session: &Session<'_>, duration: Duration) -> Result<()> {
    let (_, window) = session.foreground().ok_or(FOCUS)?;
    let end = Instant::now() + duration;
    while Instant::now() < end {
        let left = end.saturating_duration_since(Instant::now());
        if !session.wait(left.min(Duration::from_millis(50))) || !window.active() {
            return Err(FOCUS);
        }
    }
    Ok(())
}

fn capture<'a>(session: &'a Session<'_>) -> Result<Frame<'a>> {
    let (_, window) = session.foreground().ok_or(FOCUS)?;
    let frame = session.capture().ok_or("商店截图失败。")?;
    if (frame.width(), frame.height()) != (1280, 720) {
        return Err("商店扫描需要 1280×720 的识别画面。");
    }
    if !window.active() {
        return Err(FOCUS);
    }
    Ok(frame)
}

struct History {
    name: String,
    dir: PathBuf,
}

impl History {
    fn new(root: PathBuf, name: &str) -> Result<Self> {
        let name = if name.trim().is_empty() {
            "default"
        } else {
            name.trim()
        };
        if name.len() > 128
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err("商店识别流水线名称无效。");
        }
        Ok(Self {
            name: name.to_owned(),
            dir: root.join("config/shop_item_scan"),
        })
    }
    fn add(&self, mut item: Value) {
        item["at"] = json!(Local::now().to_rfc3339_opts(SecondsFormat::Secs, false));
        item["name"] = json!(self.name);
        if self.append(item).is_err() {
            eprintln!("商店扫描历史写入失败。");
        }
    }
    fn append(&self, item: Value) -> std::io::Result<()> {
        static LOCK: Mutex<()> = Mutex::new(());
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("{}.json", self.name));
        let mut entries: Vec<Value> = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        entries.push(item);
        let file = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer_pretty(&file, &entries[entries.len().saturating_sub(50)..])?;
        file.persist(path)?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Task {
    #[serde(default)]
    pipeline_name: String,
    #[serde(flatten)]
    identity: Identity,
    steps: Vec<Step>,
}

impl Task {
    fn execute(&self, session: &Session<'_>, node: &str) -> Result<()> {
        if self.steps.is_empty() {
            return Err("格连商店识别流水线缺少 steps 参数。");
        }
        let history = History::new(crate::data_dir(), &self.pipeline_name)?;
        let (route, publish) = match self.steps.split_last() {
            Some((Step::Publish { publish_shop_items }, rest)) => (rest, Some(publish_shop_items)),
            _ => (self.steps.as_slice(), None),
        };
        if route.iter().any(|s| matches!(s, Step::Publish { .. })) {
            return Err("发布步骤必须位于扫描末尾。");
        }
        let mut scan = Scan::default();
        scan.walk(session, &history, route)?;
        let upload = publish.is_some() && self.identity.provided();
        let check = publish.and_then(|p| p.catalog_check).unwrap_or(true);
        let log = |text: &str| message::write(node, text);
        if scan.names.is_empty() {
            log("识别结果：（未识别到文字）");
            log("是否上传到聚合站：否");
            return Ok(());
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "无法启动商品目录校验。")?;
        runtime.block_on(async {
            let server = Arc::new(AggregatorState::new(None).map_err(|_| "无法加载聚合站服务。")?);
            let catalog = if check {
                Catalog::resolve(&server, &scan.names, session).await?
            } else {
                Catalog::local(&scan.names)
            };
            let items = &catalog.items;
            if items.is_empty() {
                log("识别结果：（未识别到文字）");
            } else {
                log(&format!("识别结果：{}", items.join(" / ")));
            }
            if upload && catalog.offline {
                log("[警告] 聚合站目录校验网络异常，已跳过自动上传，未上传到聚合站。");
            }
            if upload && !catalog.offline && !items.is_empty() {
                log("扫描内容完毕，正在上传聚合站。");
                let ids = publish::upload(&server, session, &self.identity, items).await?;
                history.add(
                    json!({"publish":{"published_items":items,"skipped_items":[],"ids":ids,
                "state_path":crate::data_dir().join("config/aggregator")}}),
                );
                log("是否上传到聚合站：是");
            } else {
                log("是否上传到聚合站：否");
            }
            Ok(())
        })
    }
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    let Ok(task) = serde_json::from_str::<Task>(args.param) else {
        message::notify(context, args.node_name, "商店识别流水线参数无效。");
        return false;
    };
    input::run(context, |session| {
        if let Err(e) = task.execute(session, args.node_name) {
            if !session.stopping() {
                message::notify(context, args.node_name, e);
            }
            return false;
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_shipped_route_without_input_or_network() {
        let file: Value =
            serde_json::from_str(include_str!("../../../../../../../tasks/ShopItemScan.json"))
                .unwrap();
        let params =
            &file["task"][0]["pipeline_override"]["MaaPetit_ShopItemScan"]["custom_action_param"];
        let task: Task = serde_json::from_value(params.clone()).unwrap();
        assert!(matches!(task.steps.first(), Some(Step::Gate { .. })));
        assert!(matches!(task.steps.last(), Some(Step::Publish { .. })));
        assert!(!task.identity.provided());
    }
    #[test]
    fn append_legacy_history_without_overwriting_outside_directory() {
        let root = tempfile::tempdir().unwrap();
        assert!(History::new(root.path().to_owned(), "../outside").is_err());
        let h = History::new(root.path().to_owned(), "shop_item_scan").unwrap();
        fs::create_dir_all(&h.dir).unwrap();
        let path = h.dir.join("shop_item_scan.json");
        fs::write(
            &path,
            serde_json::to_vec(&(0..50).collect::<Vec<_>>()).unwrap(),
        )
        .unwrap();
        h.add(json!({"gate":"进入格连商店","matched":true}));
        let items: Vec<Value> = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(items.len(), 50);
        assert_eq!(items[0], 1);
        assert_eq!(items[49]["name"], "shop_item_scan");
        assert_eq!(items[49]["matched"], true);
    }
}
