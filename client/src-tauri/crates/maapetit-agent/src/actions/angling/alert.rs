//! A blocking toast ends this run without dismissing a dialog or switching storage.
use super::{
    super::{vision::Frame, zh},
    Result,
};

pub(super) fn check(frame: &Frame<'_>) -> Result {
    if (frame.width(), frame.height()) != (1280, 720) {
        return Err("钓鱼提示识别需要 1280×720 画面。");
    }
    // One read covers both the tool toast and the central capacity dialog.
    let mut hits = frame
        .masked_uid()
        .and_then(|masked| masked.ocr([260, 100, 760, 460]))
        .ok_or("无法检查钓鱼提示。")?;
    hits.sort_by_key(|hit| (hit.rect.y / 16, hit.rect.x));
    classify(hits.iter().map(|hit| hit.text.as_str()))
}

fn classify<'a>(labels: impl IntoIterator<Item = &'a str>) -> Result {
    let text: String = labels
        .into_iter()
        .flat_map(str::chars)
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let text = zh::normalize(&text).to_lowercase();
    let matches = |patterns: &[&str]| patterns.iter().any(|word| text.contains(word));
    if text.contains("联机生机值已耗尽") {
        return Err("联机生机值已耗尽");
    }
    if matches(&[
        "仓库已满",
        "仓库空间不足",
        "请先清理仓库",
        "仓储空间不足",
        "storageisfull",
        "storagefull",
        "warehouseisfull",
        "warehousefull",
    ]) {
        return Err("仓库已满");
    }
    if matches(&[
        "背包已满",
        "背包空间不足",
        "请先清理背包",
        "inventoryisfull",
        "backpackisfull",
        "inventoryfull",
        "backpackfull",
        "bagfull",
        "túiđãđầy",
        "バッグがいっぱいです",
        "가방가득참",
    ]) {
        return Err("背包已满");
    }
    // The food menu itself describes exhaustion. Match the actual tool warning.
    if matches(&[
        "没有力气时无法使用工具",
        "力气已耗尽",
        "体力已耗尽",
        "outofstrength",
        "スタミナがないときは道具が使えません",
        "スタミナがない时は道具が使えません",
    ]) {
        return Err("体力耗尽");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::classify;

    #[test]
    fn identifies_full_storage_and_split_backpack_notices() {
        assert_eq!(classify(["背 包 已", "滿，請先清理背包"]), Err("背包已满"));
        assert_eq!(classify(["Your Backpack", " Is Full!"]), Err("背包已满"));
        assert_eq!(classify(["倉庫空間不足"]), Err("仓库已满"));
        assert_eq!(classify(["背包已满，仓库已满"]), Err("仓库已满"));
    }

    #[test]
    fn distinguishes_vitality_from_tool_exhaustion_and_help() {
        assert_eq!(classify(["联机生机值已耗尽！"]), Err("联机生机值已耗尽"));
        for text in [
            "没有力气时无法使用工具，试试摇树或烹饪",
            "スタミナがない時は道具が使えません",
            "You can't use tools when you're out of Strength.",
        ] {
            assert_eq!(classify([text]), Err("体力耗尽"));
        }
        for text in [
            "力气耗尽时可依次食用",
            "无法使用工具",
            "道具が使えません",
            "スタミナがないときは食事をしましょう",
            "今日熟练度已满",
            "已放入仓库",
            "",
        ] {
            assert_eq!(classify([text]), Ok(()));
        }
    }
}
