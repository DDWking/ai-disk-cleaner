//! WPF classification snapshots are read-only. Explicit corrections share the
//! WPF purpose file; neither type of label authorizes a cleanup action.
mod edit;
use crate::{
    ai::valid_legacy_purpose,
    keep::KeepList,
    model::{self, Advice, Entry},
    scan, tr,
};
use chrono::DateTime;
pub use edit::save_correction;
use serde_json::Value;
use std::{
    collections::HashMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ROWS: usize = 16_384;
const PURPOSE_FILE: &str = "folder-purpose.json";
const TTL: Duration = Duration::from_secs(30 * 86_400);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    User,
    Ai,
    Category,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => tr!("用户纠正"),
            Self::Ai => tr!("旧版 AI 识别"),
            Self::Category => tr!("旧版分类"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Label {
    pub text: String,
    pub source: Source,
}

#[derive(Clone, Debug, Default)]
pub struct Labels {
    // Duplicate normalized paths are ambiguous; retain a tombstone for them.
    rows: HashMap<String, Option<Label>>,
    saved: Option<SystemTime>,
}

fn directory() -> Option<PathBuf> {
    let dir = match env::var("DASHAOHUO_CONFIG_DIR") {
        Ok(s) if !s.trim().is_empty() => PathBuf::from(s.trim()),
        Err(env::VarError::NotUnicode(_)) => return None,
        _ => PathBuf::from(env::var_os("APPDATA")?).join("DashaoHuo"),
    };
    dir.is_absolute().then_some(dir)
}

fn read(path: &Path) -> Option<Value> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || scan::is_link(&meta) || meta.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).ok()
}

fn normalized(path: &str) -> Option<String> {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let [letter, b':', b'\\' | b'/', ..] = path.as_bytes() else {
        return None;
    };
    if !letter.is_ascii_alphabetic() || path.len() > 32767 || path.chars().any(char::is_control) {
        return None;
    }
    let clean = path.trim_end_matches(['/', '\\']).replace('/', "\\");
    if clean
        .split('\\')
        .skip(1)
        .any(|p| p.is_empty() || p.ends_with(['.', ' ']) || p.contains(':'))
    {
        return None;
    }
    Some(clean.to_lowercase())
}

fn saved_time(value: &Value, now: SystemTime) -> Option<SystemTime> {
    let timestamp = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    let saved = UNIX_EPOCH.checked_add(Duration::from_nanos(
        timestamp.timestamp_nanos_opt()?.try_into().ok()?,
    ))?;
    (now.duration_since(saved).ok()? < TTL).then_some(saved)
}

fn purpose(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| valid_legacy_purpose(text))
}

/// A volume-wide job can encounter a folder whose parent was never opened.
/// Read all manual paths once on the worker, independently of the current page.
pub fn correction_paths() -> Result<Vec<PathBuf>, String> {
    let unavailable = tr!("无法核对手动纠正记录，请检查后重试");
    let file = directory().ok_or(unavailable)?.join(PURPOSE_FILE);
    if matches!(fs::symlink_metadata(&file), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(Vec::new());
    }
    let value = read(&file).ok_or(unavailable)?;
    let rows = value
        .as_object()
        .filter(|rows| rows.len() <= MAX_ROWS)
        .ok_or(unavailable)?;
    rows.iter()
        .map(|(key, row)| {
            let path = row[0].as_str().ok_or(unavailable)?;
            let name = normalized(path).ok_or(unavailable)?;
            if normalized(key).as_ref() != Some(&name) {
                return Err(unavailable.to_owned());
            }
            Ok(PathBuf::from(path))
        })
        .collect()
}

impl Labels {
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Call on a worker. Missing or malformed files never interrupt browsing.
    pub fn load(parent: &Path) -> Self {
        let Some(dir) = directory() else {
            return Self::default();
        };
        Self::load_at(&dir, parent, SystemTime::now())
    }

    fn load_at(dir: &Path, parent: &Path, now: SystemTime) -> Self {
        let mut result = Self::default();
        let Some(parent) = parent.to_str().and_then(normalized) else {
            return result;
        };
        let drive = parent[..2].to_ascii_uppercase();
        let file = dir.join(format!("virtual-classify-{}.json", &drive[..1]));
        if let Some(snap) = read(&file)
            && snap["Version"] == 1
            && snap["Drive"]
                .as_str()
                .and_then(normalized)
                .is_some_and(|s| s.eq_ignore_ascii_case(&drive))
            && let Some(saved) = saved_time(&snap["SavedAtUtc"], now)
            && let Some(rows) = snap["Entries"]
                .as_object()
                .filter(|rows| rows.len() <= MAX_ROWS)
            && let Some(categories) = snap["Categories"]
                .as_array()
                .filter(|cats| cats.len() <= 128)
        {
            result.saved = Some(saved);
            let names: HashMap<_, _> = categories
                .iter()
                .filter_map(|cat| {
                    let id = cat["Id"].as_str()?;
                    if id.is_empty()
                        || id.eq_ignore_ascii_case("__keep__")
                        || cat["Enabled"] != true
                    {
                        return None;
                    }
                    Some((id, &cat["Name"]))
                })
                .collect();
            for (path, row) in rows {
                let Some(key) = child(&parent, path) else {
                    continue;
                };
                let Some(category) = row["c"].as_str().and_then(|id| names.get(id)) else {
                    continue;
                };
                let label = if snap["HasAiResults"] == true
                    && row["a"] == true
                    && let Some(reason) = purpose(&row["r"])
                {
                    Label {
                        text: reason.into(),
                        source: Source::Ai,
                    }
                } else if let Some(name) = purpose(category) {
                    Label {
                        text: name.into(),
                        source: Source::Category,
                    }
                } else {
                    continue;
                };
                result.insert(key, label);
            }
        }
        // Unlike a classification snapshot, user corrections are durable WPF
        // preferences (key -> [path, purpose, category]), with no expiry field.
        if let Some(Value::Object(rows)) = read(&dir.join(PURPOSE_FILE))
            && rows.len() <= MAX_ROWS
        {
            let mut corrections = Self::default();
            for (path, row) in rows {
                if let Some(key) = child(&parent, &path)
                    && row[0].as_str().and_then(normalized).as_ref() == Some(&key)
                    && let Some(text) = purpose(&row[1])
                {
                    corrections.insert(
                        key,
                        Label {
                            text: text.into(),
                            source: Source::User,
                        },
                    );
                }
            }
            result.rows.extend(corrections.rows);
        }
        result
    }

    fn insert(&mut self, key: String, label: Label) {
        self.rows
            .entry(key)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(label));
    }

    pub fn find(&self, item: &Entry, keep: &KeepList) -> Option<&Label> {
        if self.rows.is_empty()
            || !item.is_dir
            || !item.complete
            || item.advice == Advice::Protected
        {
            return None;
        }
        let label = self.rows.get(&normalized(item.path.to_str()?)?)?.as_ref()?;
        if (label.source != Source::User && item.modified? > self.saved?)
            || keep.covers(&item.path)
            || model::analyze(item).1 == Advice::Protected
        {
            return None;
        }
        Some(label)
    }
}

fn child(parent: &str, path: &str) -> Option<String> {
    let key = normalized(path)?;
    (key.rsplit_once('\\')?.0 == parent).then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;
    use serde_json::json;

    const SNAPSHOT: &str = "virtual-classify-Q.json";
    const CORRECTIONS: &str = "folder-purpose.json";
    const SAVED: u64 = 1_767_225_600;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let path = env::temp_dir().join(format!("legacy-{}-{name}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn save(&self, name: &str, data: &Value) {
            fs::write(self.0.join(name), format!("\u{feff}{data}")).unwrap();
        }
        fn load(&self, now: u64) -> Labels {
            Labels::load_at(
                &self.0,
                Path::new(r"Q:\"),
                UNIX_EPOCH + Duration::from_secs(now),
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in [SNAPSHOT, CORRECTIONS] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    fn folder(path: &str) -> Entry {
        Entry {
            path: path.into(),
            name: path.rsplit('\\').next().unwrap().into(),
            is_dir: true,
            size: 1024,
            complete: true,
            modified: Some(UNIX_EPOCH + Duration::from_secs(SAVED)),
            kind: Kind::Other,
            advice: Advice::Review,
        }
    }

    fn snapshot() -> Value {
        json!({"Version":1,"Drive":"Q:\\","SavedAtUtc":"2026-01-01T00:00:00.0000000Z", "HasAiResults":true,
        "Categories":[{"Id":"dev","Name":"开发工具","Enabled":true},
            {"Id":"old","Name":"旧用途","Enabled":false},
            {"Id":"__keep__","Name":"保留","Enabled":true}],
        "Entries":{
            "q:/Studio/":{"c":"dev","r":"创作工具","a":true},
            "Q:/Local":{"c":"dev","r":"局部规则","a":false},
            "Q:/Hidden":{"c":"old","r":"旧项目","a":true},
            "Q:/Reserved":{"c":"__keep__","r":"旧项目","a":true},
            "Q:/Studio/Sub":{"c":"dev","r":"子目录","a":true},
            "Q:/Unsafe":{"c":"dev","r":"建议删除全部","a":true}
        }})
    }

    #[test]
    fn wpf_labels_are_read_only_and_scoped_to_direct_children() {
        let dir = Fixture::new("labels");
        let data = snapshot();
        dir.save(SNAPSHOT, &data);
        let labels = dir.load(SAVED + 10);
        let keep = KeepList::default();
        let lookup = |path| {
            labels
                .find(&folder(path), &keep)
                .map(|l| (l.source, l.text.as_str()))
        };
        assert_eq!(lookup(r"\\?\Q:\STUDIO"), Some((Source::Ai, "创作工具")));
        assert_eq!(lookup(r"Q:\Local"), Some((Source::Category, "开发工具")));
        assert_eq!(lookup(r"Q:\Unsafe"), Some((Source::Category, "开发工具")));
        for path in [
            r"Q:\Hidden",
            r"Q:\Reserved",
            r"Q:\Studio\Sub",
            r"Q:\Studio2",
            r"S:\Studio",
        ] {
            assert_eq!(lookup(path), None);
        }
        assert_eq!(
            fs::read_to_string(dir.0.join(SNAPSHOT)).unwrap(),
            format!("\u{feff}{data}")
        );
        assert!(!dir.0.join(CORRECTIONS).exists());
    }

    #[test]
    fn corrections_override_ambiguous_snapshots_but_duplicate_corrections_do_not_win() {
        let dir = Fixture::new("corrections");
        let mut data = snapshot();
        data["Entries"][r"Q:\STUDIO"] = json!({"c":"dev", "r":"重复用途", "a":true});
        dir.save(SNAPSHOT, &data);
        let mut entry = folder(r"Q:\Studio");
        let keep = KeepList::default();
        assert!(dir.load(SAVED).find(&entry, &keep).is_none());
        let mut corrections = json!({"q:/studio":["Q:\\Studio", "个人素材库", "资料"],
            "Q:/Local":["Q:/Local", "手动用途", "资料"],
            "Q:/Incorrect":["Q:/Studio", "不匹配", "资料"],
            "Q:/Invalid":["Q:/Invalid", "点击清理", "资料"]});
        dir.save(CORRECTIONS, &corrections);
        let labels = dir.load(SAVED);
        assert_eq!(
            labels.find(&folder(r"Q:\Local"), &keep).unwrap().source,
            Source::User
        );
        assert!(labels.find(&folder(r"Q:\Incorrect"), &keep).is_none());
        assert!(labels.find(&folder(r"Q:\Invalid"), &keep).is_none());
        entry.modified = None;
        for now in [SAVED, SAVED + TTL.as_secs()] {
            assert_eq!(
                dir.load(now).find(&entry, &keep),
                Some(&Label {
                    source: Source::User,
                    text: "个人素材库".into()
                })
            );
        }
        corrections[r"Q:\STUDIO"] = json!(["q:/studio", "冲突用途", "资料"]);
        dir.save(CORRECTIONS, &corrections);
        assert!(dir.load(SAVED).find(&entry, &keep).is_none());
    }

    #[test]
    fn changed_or_unreliable_folders_never_inherit_classification() {
        let dir = Fixture::new("freshness");
        dir.save(SNAPSHOT, &snapshot());
        let entry = folder(r"Q:\Studio");
        let keep = KeepList::default();
        assert!(dir.load(SAVED - 1).find(&entry, &keep).is_none());
        assert!(
            dir.load(SAVED + TTL.as_secs())
                .find(&entry, &keep)
                .is_none()
        );
        let labels = dir.load(SAVED + 60);
        assert!(labels.find(&entry, &keep).is_some());
        for bad in [
            Entry {
                modified: None,
                ..folder(r"Q:\Studio")
            },
            Entry {
                modified: Some(UNIX_EPOCH + Duration::from_secs(SAVED + 1)),
                ..folder(r"Q:\Studio")
            },
            Entry {
                is_dir: false,
                ..folder(r"Q:\Studio")
            },
            Entry {
                complete: false,
                ..folder(r"Q:\Studio")
            },
            Entry {
                advice: Advice::Protected,
                ..folder(r"Q:\Studio")
            },
        ] {
            assert!(labels.find(&bad, &keep).is_none());
        }
    }

    #[test]
    fn page_prioritizes_manual_labels_and_rechecks_protection() {
        use crate::{page::Page, scan::Update};
        let dir = Fixture::new("page");
        dir.save(SNAPSHOT, &snapshot());
        dir.save(
            CORRECTIONS,
            &json!({"Q:/Studio":["Q:/Studio", "个人素材库", "资料"]}),
        );
        let mut page = Page::new(PathBuf::from(r"Q:\"));
        let manual = folder(r"Q:\Studio");
        let other = folder(r"Q:\Local");
        page.apply(Update::Listed(vec![manual.clone(), other.clone()]));
        let totals = page.totals.clone();
        page.apply(Update::Legacy(dir.load(SAVED + 10)));
        page.apply(Update::Done);
        page.visible = vec![0, 1];
        assert!(!page.explanation(0).contains("无法确认用途"));
        assert_eq!(page.purpose_counts(), (0, 2));
        assert_eq!(page.purpose(1), Some(("开发工具", crate::tr!("旧版分类"))));
        let candidates = page.recognition_items(1);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].path, other.path);
        page.identified(manual.path.clone(), "冲突用途".into());
        page.identified(other.path.clone(), "最新用途".into());
        assert_eq!(
            page.purpose(0),
            Some(("个人素材库", crate::tr!("用户纠正")))
        );
        assert_eq!(page.purpose(1), Some(("最新用途", crate::tr!("AI 识别"))));
        assert_eq!(page.purpose_counts(), (1, 1));
        assert_eq!(page.totals, totals);
        dir.save("keep-list.json", &json!([{"Path":"Q:\\Studio\\Sub"}]));
        let path = dir.0.join("keep-list.json");
        let keep = KeepList::open(path.clone()).unwrap();
        fs::remove_file(path).unwrap();
        page.refresh_protection(&keep);
        assert_eq!(page.purpose(0), None);
        assert_eq!(page.purpose_counts(), (1, 0));
        page.refresh_protection(&KeepList::default());
        assert_eq!(
            page.purpose(0),
            Some(("个人素材库", crate::tr!("用户纠正")))
        );
        assert_eq!(page.purpose(1), Some(("最新用途", crate::tr!("AI 识别"))));
        page.apply(Update::Listed(vec![other]));
        assert_eq!(page.purpose_counts(), (0, 0));
    }

    #[test]
    fn invalid_data_is_ignored_without_rewriting_files() {
        let dir = Fixture::new("invalid");
        let mut data = snapshot();
        data["Drive"] = json!("S:\\");
        dir.save(SNAPSHOT, &data);
        assert!(dir.load(SAVED).rows.is_empty());
        let path = dir.0.join(SNAPSHOT);
        fs::write(&path, "{[").unwrap();
        assert!(dir.load(SAVED).rows.is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{[");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert!(dir.load(SAVED).rows.is_empty());
    }
}
