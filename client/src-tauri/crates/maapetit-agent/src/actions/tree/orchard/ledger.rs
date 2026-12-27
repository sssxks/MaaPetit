use super::{harvest::Book, *};
use serde::{de::MapAccess, ser::SerializeMap, Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
const BAD: &str = "当日树位记录损坏，停止输入以免重复挥斧";

#[derive(Default)]
struct Returns(Vec<(String, (String, i32))>);
impl Serialize for Returns {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}
impl<'de> Deserialize<'de> for Returns {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Ordered;
        impl<'de> serde::de::Visitor<'de> for Ordered {
            type Value = Returns;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("ordered tree visits")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut m: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut out = Returns::default();
                while let Some(p) = m.next_entry()? {
                    out.0.push(p);
                }
                Ok(out)
            }
        }
        d.deserialize_map(Ordered)
    }
}
#[derive(Serialize, Deserialize, Default)]
struct Daily {
    day: String,
    trees: BTreeMap<String, i32>,
    #[serde(default)]
    results: BTreeMap<String, (String, String, u32)>,
    #[serde(default)]
    returns: Returns,
}
fn point(key: &str) -> Option<Point> {
    let (a, b) = key.split_once(',')?;
    let (x, y) = (a.parse::<i32>().ok()?, b.parse::<i32>().ok()?);
    (format!("{x},{y}") == key).then_some(Point(x as f64, y as f64))
}
impl Daily {
    fn load(file: &Path, day: &str) -> Result<Self> {
        let empty = || Self {
            day: day.into(),
            ..Self::default()
        };
        let data = match fs::read(file) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty()),
            Err(_) => return Err(IO),
        };
        #[derive(Deserialize)]
        struct Date {
            day: String,
        }
        if serde_json::from_slice::<Date>(&data).map_err(|_| BAD)?.day != day {
            return Ok(empty());
        }
        let doc: Self = serde_json::from_slice(&data).map_err(|_| BAD)?;
        if doc
            .trees
            .iter()
            .any(|(k, n)| point(k).is_none() || !(1..=3).contains(n))
            || doc
                .returns
                .0
                .iter()
                .any(|(k, (_, s))| !doc.trees.contains_key(k) || !(-1..=1).contains(s))
            || doc.results.iter().any(|(k, (_, s, _))| {
                !doc.trees.contains_key(k)
                    || !matches!(
                        s.as_str(),
                        "verified" | "partial" | "unconfirmed" | "no_receipt"
                    )
            })
        {
            return Err(BAD);
        }
        Ok(doc)
    }
    fn key(&self, p: Point) -> Option<String> {
        self.trees
            .keys()
            .filter_map(|k| Some((k, point(k)?.dist(p))))
            .filter(|(_, d)| *d < 12.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(k, _)| k.clone())
    }
    fn merge(&mut self, old: Daily) {
        for (k, v) in old.trees {
            self.trees.entry(k).or_insert(v);
        }
        for (k, v) in old.results {
            self.results.entry(k).or_insert(v);
        }
        let mut pending = old.returns;
        for (k, v) in self.returns.0.drain(..) {
            if let Some(r) = pending.0.iter_mut().find(|r| r.0 == k) {
                r.1 = v;
            } else {
                pending.0.push((k, v));
            }
        }
        self.returns = pending;
    }
}
fn hash(key: &str) -> String {
    format!("{:x}", Sha256::digest(key.as_bytes()))[..16].into()
}
fn day(root: &Path) -> Result<String> {
    maapetit_account::catch_day(root, chrono::Utc::now()).map_err(|_| "无法获取服务器日期")
}
pub(super) struct Ledger {
    root: PathBuf,
    dir: PathBuf,
    account: String,
    old: String,
    token: String,
    pub day: String,
    pub deferred: HashSet<usize>,
}
impl Ledger {
    pub fn new(root: PathBuf, dir: PathBuf, uid: &str, token: &str) -> Result<Self> {
        if uid.is_empty() || !uid.bytes().all(|c| c.is_ascii_digit()) {
            return Err("未确认游戏账号，停止输入");
        }
        Ok(Self {
            day: day(&root)?,
            root,
            dir,
            account: hash(&format!("CN:{uid}")),
            old: hash(uid),
            token: token.into(),
            deferred: HashSet::new(),
        })
    }
    fn path(&self, account: &str) -> PathBuf {
        self.dir.join(format!("daily-{account}.json"))
    }
    fn anonymous(&self) -> Result<Daily> {
        Daily::load(&self.path(&hash("default")), &self.day)
    }
    fn read(&self) -> Result<(fs::File, Daily)> {
        let config = self.root.join("config");
        fs::create_dir_all(&config).map_err(|_| IO)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(config.join("account_state.lock"))
            .map_err(|_| IO)?;
        file.try_lock().map_err(|_| "账号记录正由其他任务使用")?;
        if self.day != day(&self.root)? {
            return Err("游戏日发生变化，请重新启动任务");
        }
        let mut data = Daily::load(&self.path(&self.account), &self.day)?;
        data.merge(Daily::load(&self.path(&self.old), &self.day)?);
        Ok((file, data))
    }
    fn write(&self, d: &Daily) -> Result {
        write(
            &self.path(&self.account),
            &serde_json::to_vec(d).map_err(|_| BAD)?,
        )
    }
    pub fn selection(&self, trees: &[Tree]) -> Result<(Vec<Tree>, usize)> {
        let (_lock, d) = self.read()?;
        let anon = self.anonymous()?;
        let mut left = Vec::new();
        let mut count = 0;
        let mut used = HashSet::new();
        for &t in trees {
            let Some(k) = d.key(t.center) else {
                if anon.key(t.center).is_none() {
                    left.push(t);
                }
                continue;
            };
            if !used.insert(k.clone()) {
                return Err("两个选中点匹配到同一棵已登记的树，请重新选择");
            }
            if d.results.get(&k).is_some_and(|(origin, s, n)| {
                origin == &self.token && matches!(s.as_str(), "verified" | "partial") && *n > 0
            }) {
                count += 1;
            }
        }
        Ok((left, count))
    }
    pub fn reserve(&self, t: Tree, uid: &str) -> Result<i32> {
        if self.account != hash(&format!("CN:{uid}")) {
            return Err("无法确认仍为同一游戏账号，未挥斧");
        }
        let (_lock, mut d) = self.read()?;
        if self.anonymous()?.key(t.center).is_some() {
            return Err("旧版已匿名预留此树位，今天不再挥斧");
        }
        let k = d.key(t.center).unwrap_or_else(|| {
            format!(
                "{},{}",
                t.center.0.round_ties_even() as i32,
                t.center.1.round_ties_even() as i32
            )
        });
        let remaining = 3 - d.trees.get(&k).copied().unwrap_or(0);
        if remaining <= 0 {
            return Err("此树位已达到当日上限");
        }
        d.trees.insert(k, 3);
        self.write(&d)?;
        Ok(remaining)
    }
    pub fn count(&self, t: Tree) -> Result<i32> {
        let (_lock, d) = self.read()?;
        Ok(d.key(t.center).map_or(0, |k| d.trees[&k]))
    }
    pub fn sync(&self, b: &Book) -> Result {
        if !b.attempts.is_empty() {
            let (_lock, mut d) = self.read()?;
            for a in b.attempts.iter().filter(|a| a.reserved > 0) {
                let k = d
                    .key(a.tree.center)
                    .ok_or("找不到本棵的预留记录，请核对当前账号和游戏日")?;
                d.results
                    .insert(k.clone(), (self.token.clone(), a.status().into(), a.wood()));
                if a.cost().is_some() && !d.returns.0.iter().any(|r| r.0 == k) {
                    d.returns.0.push((k, (self.token.clone(), a.tree.side)));
                }
            }
            self.write(&d)?;
        }
        write(
            &self.dir.join("last_run.json"),
            &b.snapshot(&self.day, &self.token).to_string().into_bytes(),
        )
    }
    pub fn pending(&self, trees: &[Tree], left: &[Tree]) -> Result<Vec<Tree>> {
        let (_lock, d) = self.read()?;
        let mut todo = Vec::new();
        for (k, (origin, side)) in d.returns.0.iter().rev() {
            if origin != &self.token || *side == 0 {
                continue;
            }
            if let Some(&t) = trees.iter().find(|t| {
                !self.deferred.contains(&t.index)
                    && !left.iter().any(|p| p.index == t.index)
                    && d.key(t.center).as_ref() == Some(k)
            }) {
                todo.push(Tree { side: *side, ..t });
            }
        }
        Ok(todo)
    }
    pub fn checked(&self, t: Tree) -> Result {
        let (_lock, mut d) = self.read()?;
        let key = d.key(t.center).ok_or("折返目标缺少当日记录")?;
        let r = d
            .returns
            .0
            .iter_mut()
            .find(|r| r.0 == key)
            .ok_or("折返目标缺少当日记录")?;
        r.1 = (self.token.clone(), 0);
        self.write(&d)
    }
    pub fn refresh(&self) -> Result {
        let (_lock, d) = self.read()?;
        let Ok(page) = fs::read_to_string(self.dir.join("picker.html")) else {
            return Ok(());
        };
        let Some((_, raw)) = page.split_once("const data=") else {
            return Ok(());
        };
        let Some(Ok(mut state)) = serde_json::Deserializer::from_str(raw)
            .into_iter::<Value>()
            .next()
        else {
            return Ok(());
        };
        if state["version"] != self.token {
            return Ok(());
        }
        let mut markers = Vec::new();
        for k in d.trees.keys() {
            let p = point(k).ok_or(BAD)?;
            let (s, n) = d
                .results
                .get(k)
                .filter(|r| r.0 == self.token)
                .map_or(("reserved", 0), |r| (r.1.as_str(), r.2));
            markers.push(json!([p.0 as i32, p.1 as i32, s, n]));
        }
        state["progress"] = json!({"day":self.day,"trees":markers,"legend":{"verified":["已到账","Wood received"],"partial":["部分命中且已到账","Partial hit, wood received"],"no_receipt":["命中未到账","Hit, no wood verified"],"unconfirmed":["已尝试，未确认命中","Hit not confirmed"],"reserved":["已预留","Reserved"]}});
        picker(&self.dir, state)
    }
}
#[test]
fn durable_reservation_and_receipt() {
    let root = tempfile::tempdir().unwrap();
    let token = "ac0123456789";
    let open = || {
        Ledger::new(
            root.path().into(),
            root.path().join("orchard"),
            "123456789",
            token,
        )
        .unwrap()
    };
    let ledger = open();
    let trees = Selection::parse("ac0123456789|42,580;84,580|")
        .unwrap()
        .trees;
    let t = trees[0];
    assert!(ledger.reserve(t, "987654321").is_err());
    assert_eq!(ledger.reserve(t, "123456789").unwrap(), 3);
    assert!(open().reserve(t, "123456789").is_err());
    let mut book = Book::default();
    let i = book.begin(t, t.stand()).unwrap();
    book.attempts[i].reserved = 3;
    book.attempts[i].levels = vec![21, 19, 20];
    book.receive(&[("wood".into(), 2)].into(), Some(i), false)
        .unwrap();
    assert_eq!(book.count(), 0);
    book.attempts[i].levels = vec![21, 19, 18];
    book.receive(&[("wood".into(), 1)].into(), Some(i), true)
        .unwrap();
    ledger.sync(&book).unwrap();
    assert_eq!(open().selection(&trees).unwrap().1, 1);
    assert_eq!(open().pending(&trees, &[]).unwrap().len(), 1);
    open().checked(t).unwrap();
    ledger.sync(&book).unwrap();
    assert!(open().pending(&trees, &[]).unwrap().is_empty());
    assert_eq!(book.snapshot(&ledger.day, token)["unassigned"]["wood"], 2);
    let old = ledger.path(&ledger.old);
    write(
        &old,
        json!({"day":ledger.day,"trees":{"84,580":4}})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert!(ledger.reserve(trees[1], "123456789").is_err());
}
