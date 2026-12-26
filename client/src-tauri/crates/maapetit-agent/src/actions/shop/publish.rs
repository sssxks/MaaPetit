use super::{Result, Session};
use maapetit_aggregator::{
    publication_window, AggregatorAction,
    AggregatorEndpoint::{ShopItemCatalog, ShopItems},
    AggregatorFetchRequest, AggregatorMutateRequest, AggregatorState,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, env, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, task::JoinSet, time::timeout};

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Identity {
    publish_star_code: String,
    publish_author_uid: String,
    publish_author_name: String,
}

impl Identity {
    pub(super) fn provided(&self) -> bool {
        !self.publish_star_code.trim().is_empty()
    }

    fn batch(&self, items: &[String], client: &str) -> Result<AggregatorMutateRequest> {
        let code = self.publish_star_code.trim().to_ascii_uppercase();
        let uid = self.publish_author_uid.trim();
        let name = self.publish_author_name.trim();
        if code.len() != 8
            || !code.bytes().all(|c| c.is_ascii_alphanumeric())
            || !code.bytes().any(|c| c.is_ascii_alphabetic())
        {
            return Err("星空码应为包含字母的 8 位字母数字。");
        }
        if !uid.is_empty() && (uid.len() != 9 || !uid.bytes().all(|c| c.is_ascii_digit())) {
            return Err("UID 应为 9 位数字或留空。");
        }
        if name.chars().count() > 15 {
            return Err("昵称最多 15 个字。");
        }
        Ok(AggregatorMutateRequest {
            action: AggregatorAction::CreateShopItemsBatch,
            id: None,
            data: json!({
                "starCode":code,"authorName":name,"authorUid":uid,"itemNames":items,"authorClientToken":client,
            }),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Confirmed,
    Rejected,
    Unknown,
}

fn select(names: &[String], verdicts: &[Verdict]) -> Vec<String> {
    names
        .iter()
        .enumerate()
        .filter(|&(i, name)| match verdicts[i] {
            Verdict::Confirmed => true,
            Verdict::Rejected => false,
            Verdict::Unknown => {
                (4..=15).contains(&name.chars().count())
                    && !names.iter().enumerate().any(|(j, long)| {
                        i != j && verdicts[j] == Verdict::Unknown && long.starts_with(name)
                    })
            }
        })
        .map(|(_, name)| name.clone())
        .collect()
}

pub(super) struct Catalog {
    pub(super) items: Vec<String>,
    pub(super) offline: bool,
}

impl Catalog {
    pub(super) fn local(names: &[String]) -> Self {
        Self {
            items: select(names, &vec![Verdict::Unknown; names.len()]),
            offline: false,
        }
    }

    pub(super) async fn resolve(
        server: &Arc<AggregatorState>,
        names: &[String],
        session: &Session<'_>,
    ) -> Result<Self> {
        let mut verdicts = vec![Verdict::Unknown; names.len()];
        let mut pending = JoinSet::new();
        let mut queue = names.iter().enumerate();
        let (mut failed, mut offline) = (false, false);
        loop {
            if session.stopping() {
                return Err("已停止目录校验。");
            }
            while !failed && pending.len() < 3 {
                let Some((index, name)) = queue.next() else {
                    break;
                };
                let server = Arc::clone(server);
                let keyword = name.clone();
                pending.spawn(async move {
                    let response = server
                        .fetch(AggregatorFetchRequest {
                            endpoint: ShopItemCatalog,
                            search: Some(keyword),
                            limit: Some(8),
                            ..Default::default()
                        })
                        .await;
                    (index, response)
                });
            }
            let next = match timeout(Duration::from_millis(50), pending.join_next()).await {
                Err(_) => continue,
                Ok(None) => break,
                Ok(Some(next)) => next,
            };
            let (index, response) = next.map_err(|_| "目录校验中断。")?;
            match response {
                Ok(r) if !r.stale => {
                    let found = r.data["items"].as_array().is_some_and(|list| {
                        list.iter().any(|item| {
                            item["itemName"]
                                .as_str()
                                .is_some_and(|s| s.trim() == names[index])
                        })
                    });
                    verdicts[index] = if found {
                        Verdict::Confirmed
                    } else {
                        Verdict::Rejected
                    };
                }
                Err(e) if e.code == "INVALID_REQUEST" => failed = true,
                _ => {
                    failed = true;
                    offline = true;
                }
            }
        }
        Ok(Self {
            items: select(names, &verdicts),
            offline,
        })
    }
}

type Tokens = BTreeMap<String, String>;
const HOST_FAILURE: &str = "发布凭证不可用，请检查宿主、系统凭据库及数据目录。";
const SAVE_FAILURE: &str =
    "聚合站已受理本批商品，但管理凭证保存失败或不完整。请核对发布记录，勿重复发布。";

// Tokens cross only the existing host's private stdin/stdout protocol.
async fn host(window: &str, client: Option<&str>, tokens: &Tokens) -> Result<String> {
    let path = env::var_os("MAAPETIT_PUBLISH_HOST")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(HOST_FAILURE)?;
    let request = json!({"windowKey":window,"clientToken":client,"tokens":tokens}).to_string();
    let output = timeout(Duration::from_secs(20), async {
        let mut child = Command::new(path)
            .arg("--aggregator-agent-store")
            .creation_flags(0x08000000)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped host input");
        stdin.write_all(request.as_bytes()).await?;
        drop(stdin);
        child.wait_with_output().await
    })
    .await
    .map_err(|_| HOST_FAILURE)?
    .map_err(|_| HOST_FAILURE)?;
    let value = String::from_utf8(output.stdout).map_err(|_| HOST_FAILURE)?;
    if !output.status.success()
        || !(16..=512).contains(&value.len())
        || client.is_some_and(|c| c != value)
    {
        return Err(HOST_FAILURE);
    }
    Ok(value)
}

fn receipts(data: &Value, top: Option<&str>, out: &mut Tokens) {
    if let Some(list) = data.as_array() {
        for child in list {
            receipts(child, top, out);
        }
    } else if let Some(obj) = data.as_object() {
        let token = data["ownerToken"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or(top);
        let id = match &data["id"] {
            Value::String(s) => s.trim().to_owned(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        if let Some(t) = token.filter(|s| s.len() <= 512) {
            if (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            {
                out.entry(id).or_insert_with(|| t.to_owned());
            }
        }
        for key in ["item", "items", "created", "data"] {
            if let Some(child) = obj.get(key) {
                receipts(child, token, out);
            }
        }
    }
}

pub(super) async fn upload(
    server: &AggregatorState,
    session: &Session<'_>,
    identity: &Identity,
    items: &[String],
) -> Result<Vec<String>> {
    let window = publication_window(ShopItems);
    let mut expected = None;
    let mut ids = Vec::new();
    for group in items.chunks(50) {
        if session.stopping() {
            return Err("已停止发布。");
        }
        let client = host(&window, None, &Tokens::new()).await?;
        if expected.as_ref().is_some_and(|old| old != &client) {
            return Err("发布身份已变化，已停止上传。");
        }
        let request = identity.batch(group, &client)?;
        // Once accepted, persist this batch even when a stop arrives in flight.
        let response = server
            .mutate_authorized(request, || {
                !session.stopping() && publication_window(ShopItems) == window
            })
            .await
            .map_err(|_| "聚合站上传未确认，请核对发布记录。")?;
        let mut tokens = Tokens::new();
        receipts(&response.data, response.owner_token.as_deref(), &mut tokens);
        if tokens.is_empty() {
            return Err(SAVE_FAILURE);
        }
        host(&window, Some(&client), &tokens)
            .await
            .map_err(|_| SAVE_FAILURE)?;
        if tokens.len() != group.len() {
            return Err(SAVE_FAILURE);
        }
        ids.extend(tokens.into_keys());
        expected = Some(client);
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_catalog_keeps_confirmed_short_names_and_prunes_unconfirmed_prefixes() {
        use Verdict::*;
        let names = [
            "奶",
            "短名",
            "殿黄恐龙",
            "殿黄恐龙睡衣",
            "殿黄恐龙鞋",
            "确认无效",
        ]
        .map(String::from);
        assert_eq!(
            select(
                &names,
                &[Confirmed, Unknown, Unknown, Unknown, Unknown, Rejected]
            ),
            ["奶", "殿黄恐龙睡衣", "殿黄恐龙鞋"]
        );
    }
    #[test]
    fn build_only_and_process_offline_receipts() {
        let id = Identity {
            publish_star_code: "ab123456".into(),
            ..Default::default()
        };
        let req = id
            .batch(&["奶".into(), "商店摆件".into()], "test-client")
            .unwrap();
        assert_eq!(req.data["starCode"], "AB123456");
        let mut tokens = Tokens::new();
        receipts(
            &json!({"created":[{"id":1},{"id":"two","ownerToken":"child"},{"id":"../bad"},{"id":"two"}]}),
            Some("batch"),
            &mut tokens,
        );
        assert_eq!(
            tokens,
            Tokens::from([("1".into(), "batch".into()), ("two".into(), "child".into())])
        );
    }
}
