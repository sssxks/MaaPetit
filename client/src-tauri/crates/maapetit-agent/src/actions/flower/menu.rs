use super::{
    screen::{Button, Menu},
    Result, Screen, Workbench,
};
use petit_flower::Point;

impl Workbench<'_> {
    pub fn park(&self, clear: bool) -> Result<Screen> {
        self.io
            .move_to(if clear { (640, 704) } else { (650, 580) }, 300)?;
        self.io.capture()
    }

    fn camera_button(&self, button: Button) -> Result<Point> {
        for attempt in 0..6 {
            if attempt != 0 {
                self.io.wait(200)?;
            }
            let frame = self.io.capture()?;
            if let Some(point) = self.assets.button(&frame, button) {
                if !matches!(button, Button::Brush)
                    || self.assets.button(&frame, Button::Plant).is_some()
                {
                    return Ok(point);
                }
            }
        }
        Err("无法确认画笔或月亮图标，请返回「物品」后重试。".into())
    }

    fn current_menu(&self, previous: Option<Menu>) -> Result<(Menu, Screen)> {
        let mut frame = self.park(false)?;
        for attempt in 0..3 {
            if attempt > 0 {
                self.io.wait(250)?;
                frame = self.io.capture()?;
            }
            if let Some(menu) = self.assets.menu(&frame) {
                if Some(menu) != previous || attempt == 2 {
                    return Ok((menu, frame));
                }
            }
        }
        Err("无法确认当前步骤，请展开星球建设的「物品」底栏。".into())
    }

    pub fn open(&self, reset_heading: bool) -> Result<Screen> {
        use Button::*;
        let mut frame = self.io.capture()?;
        if self.assets.button(&frame, Plant).is_none()
            && self.assets.button(&frame, Selector).is_none()
        {
            if !self.io.is_main() {
                return Err("未识别到游戏主界面或星球建设，已停止操作。".into());
            }
            self.io.log("已在主界面，正在进入星球建设。");
            self.io.key(b'K', 0)?;
            self.io.wait(1400)?;
            frame = self.io.capture()?;
        }
        let items = |f: &Screen| {
            [Plant, Brush, Items]
                .iter()
                .any(|&b| self.assets.button(f, b).is_some())
        };
        if !items(&frame) && self.assets.button(&frame, Selector).is_some() {
            if let Some(moon) = self.assets.button(&frame, Moon) {
                self.io.click(moon)?;
                for _ in 0..6 {
                    self.io.wait(200)?;
                    if items(&self.io.capture()?) {
                        break;
                    }
                }
            }
        }
        if reset_heading {
            self.io.log("正在通过画笔回正镜头。");
            self.io.click(self.camera_button(Brush)?)?;
            self.io.click(self.camera_button(Moon)?)?;
        }
        let (mut menu, mut frame) = self.current_menu(None)?;
        for step in [Menu::Items, Menu::Plants] {
            if menu != step {
                continue;
            }
            let button = if step == Menu::Items { Plant } else { Flower };
            for _ in 0..3 {
                let p = self
                    .assets
                    .button(&frame, button)
                    .ok_or("未识别到植物或花卉按钮。")?;
                self.io.click(p)?;
                (menu, frame) = self.current_menu(Some(step))?;
                if menu != step {
                    break;
                }
            }
            if menu == step {
                return Err("无法切换到植物或花卉分类。".into());
            }
        }
        if menu != Menu::Flowers {
            return Err("未能打开花卉栏。".into());
        }
        self.io.log("已确认花卉栏。");
        Ok(frame)
    }
}
