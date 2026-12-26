mod assets;
mod board;
mod desktop;
mod grid;
mod inventory;
mod menu;
mod place;
mod progress;
mod screen;

use std::path::Path;

use assets::Assets;
use desktop::{Controls, Desktop};
use maa_framework::{context::Context, custom::ActionArgs};
use progress::Request;
use screen::Screen;

use super::{input, message};

type Result<T> = std::result::Result<T, String>;

struct Workbench<'a> {
    io: &'a dyn Controls,
    assets: &'a Assets,
}

impl Workbench<'_> {
    fn scan(&self, dir: &Path, id: &str) -> Result<()> {
        if id.is_empty() {
            return Err("缺少本次库存扫描标识。".into());
        }
        let frame = self.open(false)?;
        self.io.log("正在扫描花卉栏，合计各花色的花苞与花株。");
        let (stock, unreadable) = self.inventory(frame, None)?;
        let counts = stock.totals()?;
        self.io.wait(0)?;
        progress::scan(dir, id, &counts, unreadable)?;
        self.io.log(&format!(
            "已识别 {} 种花色，共 {} 株。",
            counts.len(),
            counts.iter().map(|v| v.1).sum::<u64>()
        ));
        Ok(())
    }
}

pub(super) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    input::run(context, |session| {
        let execute = || -> Result<()> {
            let request: Request =
                serde_json::from_str(args.param).map_err(|_| "请从花朵工作台启动。")?;
            let dir = crate::data_dir().join("config");
            let assets = Assets::load(Path::new("resource/data"))?;
            let io = Desktop::new(session, args.node_name)?;
            let workbench = Workbench {
                io: &io,
                assets: &assets,
            };
            match request {
                Request::Scan { scan_id } => workbench.scan(&dir, &scan_id),
                Request::Place(params) => workbench.place(&dir, &params),
            }
        };
        match execute() {
            Ok(()) => true,
            Err(error) => {
                if !session.stopping() {
                    message::notify(
                        context,
                        args.node_name,
                        &format!("【自动摆阵】已停止。{error}"),
                    );
                }
                false
            }
        }
    })
}
#[cfg(test)]
mod replay;
