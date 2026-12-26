mod local;
#[cfg(test)]
mod replay;
mod workflow;

use super::{local_ocr::Reader, message, ActionArgs, Context, Result, Session, Ui};
use maapetit_account::{
    active_redeem_codes, pending_redeem_codes, record_redeem_outcome, RedeemOutcome,
};
use std::path::Path;

#[derive(serde::Deserialize)]
struct Options {
    #[serde(default)]
    use_builtin: bool,
    #[serde(default)]
    codes: String,
}

fn valid(code: &str) -> bool {
    (1..=64).contains(&code.len()) && code.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn candidates(root: &Path, options: &Options) -> Result<Vec<String>> {
    let mut codes = if options.use_builtin {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "无法初始化兑换码目录")?;
        runtime.block_on(active_redeem_codes(root, Path::new(".")))
    } else {
        Vec::new()
    };
    codes.retain(|s| valid(s));
    for part in options
        .codes
        .split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，' | ';' | '；' | '|' | '、'))
    {
        if part.is_empty() {
            continue;
        }
        if !valid(part) {
            return Err("兑换码应为 1 到 64 个英文字母或数字");
        }
        codes.push(part.to_owned());
    }
    Ok(codes)
}

fn redeem(session: &Session<'_>, args: &ActionArgs<'_>) -> Result {
    let options: Options = serde_json::from_str(args.param).map_err(|_| "兑换参数无效")?;
    let root = crate::data_dir();
    let codes = candidates(&root, &options)?;
    let report = |text: &str| {
        message::notify(
            session.context,
            args.node_name,
            &format!("【兑换码兑换】{text}"),
        )
    };
    if codes.is_empty() {
        report("暂无可提交的兑换码。");
        return Ok(());
    }
    let mut reader = Reader::load().ok_or("无法加载本地兑换码识别模型")?;
    let initial = local::account(session, &mut reader)?;
    let pending =
        |key: &str| pending_redeem_codes(&root, key, &codes).map_err(|_| "读取兑换记录失败");
    if let Some(key) = &initial {
        if pending(key)?.is_empty() {
            report("全部兑换码均已有记录。");
            return Ok(());
        }
    }
    let ui = local::PrivateUi(session);
    workflow::navigate(&ui)?;
    let late = local::account(session, &mut reader)?;
    if matches!((&initial,&late),(Some(a),Some(b)) if a!=b) {
        return Err("账号识别结果不一致，已停止兑换");
    }
    let account = initial.or(late);
    let account = account.as_deref().unwrap_or("default");
    let codes = pending(account)?;
    let mut redeemed = 0;
    for (i, code) in codes.iter().enumerate() {
        report(&format!(
            "正在处理第 {} 个兑换码，共 {} 个。",
            i + 1,
            codes.len()
        ));
        workflow::submit(&ui, code, |frame, value| {
            local::matches(&mut reader, frame, value)
        })?;
        let (outcome, confirm) = workflow::outcome(&ui)?;
        record_redeem_outcome(&root, account, code, outcome)
            .map_err(|_| "兑换记录保存失败，已停止后续提交")?;
        if outcome == RedeemOutcome::Redeemed {
            redeemed += 1;
        }
        if let Some(point) = confirm {
            ui.click(point, 650)?;
        }
    }
    workflow::leave(&ui)?;
    report(&format!(
        "处理 {} 个兑换码，已兑换 {redeemed} 个。",
        codes.len()
    ));
    Ok(())
}

pub(in crate::actions) fn run(context: &Context, args: &ActionArgs<'_>) -> bool {
    super::run(context, args, "兑换码兑换", |session| {
        redeem(session, args)
    })
}

#[test]
fn custom_codes_remain_ordered_and_reject_unexpected_input() {
    let options = Options {
        use_builtin: false,
        codes: "ABC，DEF；GHI 123|ABC".into(),
    };
    let root = tempfile::tempdir().unwrap();
    let codes = candidates(root.path(), &options).unwrap();
    assert_eq!(
        pending_redeem_codes(root.path(), "default", &codes).unwrap(),
        ["ABC", "DEF", "GHI", "123"]
    );
    assert!(candidates(
        root.path(),
        &Options {
            codes: "ABC+DEF".into(),
            ..options
        }
    )
    .is_err());
}
