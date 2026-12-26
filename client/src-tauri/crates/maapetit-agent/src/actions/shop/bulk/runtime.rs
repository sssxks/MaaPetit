use super::viewport::Anchor;
use super::{pixels::Pixels, policy::Hit, Point, Roi};
use std::time::Duration;

macro_rules! stops {
    ($($name:ident => ($code:literal,$description:literal)),+ $(,)?)=>{
        #[derive(Debug,Clone,Copy,PartialEq,Eq)]
        pub(super) enum Stop{$($name),+}
        impl Stop{
            pub fn code(self)->&'static str{match self{$(Self::$name=>$code),+}}
            pub fn description(self)->&'static str{match self{$(Self::$name=>$description),+}}
        }
    }
}
stops! {
    Templates=>("missing_templates","无法加载商店食材模板或随包 OpenCV，任务无法启动"),
    Manual=>("manual_stop","已手动停止"),
    Input=>("input_failed","游戏失去焦点或输入中断"),
    Capture=>("capture_failed","截图失败或无法确认游戏画面比例"),
    Ocr=>("ocr_failed","文字识别失败"),
    WrongTab=>("wrong_shop_tab","当前不在「杂货小物」商店页签且未能切换成功"),
    NoShop=>("shop_not_found","未检测到杂货商店界面，请先在游戏内打开商店「杂货小物」页面"),
    Dim=>("card_dim","商品卡片持续偏暗"),
    Missing=>("card_missing","未找到商品卡片"),
    OpenTimeout=>("modal_open_timeout","等待购买弹窗超时"),
    Forbidden=>("forbidden_modal","遇到非预期弹窗或禁用词"),
    Slider=>("slider_not_max","未确认购买数量已拉满"),
    Verify=>("modal_verify_failed","商品弹窗校验失败"),
    Rejected=>("insufficient_or_rejected","余额不足或购买被拒绝"),
    Return=>("shop_return_timeout","未确认结算关闭并返回商店"),
    Reward=>("reward_not_confirmed","无法确认本轮成交"),
    Disconnect=>("network_disconnect","网络连接中断"),
    Closed=>("network_reconnected_shop_closed","重连后无法确认商店状态"),
}
pub(super) type Result<T = ()> = std::result::Result<T, Stop>;

pub(super) trait Screen {
    fn pixels(&self) -> Pixels<'_>;
    fn read(&self, roi: Roi) -> Result<Vec<Hit>>;
    fn read_at(&self, anchor: Anchor, roi: Roi) -> Result<Vec<Hit>> {
        self.read(self.pixels().view.search(roi, anchor))
    }
    fn find(&self, roi: Roi, words: &[&str]) -> Result<Option<Hit>> {
        self.find_at(Anchor::Auto, roi, words)
    }
    fn find_at(&self, anchor: Anchor, roi: Roi, words: &[&str]) -> Result<Option<Hit>> {
        let mut hits = self.read_at(anchor, roi)?;
        for word in words {
            if let Some(i) = hits.iter().position(|h| h.text.contains(word)) {
                return Ok(Some(hits.swap_remove(i)));
            }
        }
        Ok(None)
    }
}

pub(super) trait Host {
    type Frame: Screen;
    fn capture(&self) -> Result<Self::Frame>;
    fn now(&self) -> Duration;
    fn check(&self) -> Result;
    fn log(&self, text: &str);
    fn sleep(&self, ms: u64) -> Result;
    fn press(&self, point: Point, delay: u64, alt: bool) -> Result;
    fn click(&self, point: Point, delay: u64) -> Result {
        self.press(point, delay, false)
    }
    fn drag(&self, from: Point, to: Point) -> Result;
    fn scroll(&self, amount: i32) -> Result;
}
