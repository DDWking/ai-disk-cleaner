use super::{
    Advice, Entry, KeepList, Labels, MAX_BYTES, MAX_ROWS, PURPOSE_FILE, directory, model,
    normalized, scan, valid_legacy_purpose,
};
use crate::tr;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    time::SystemTime,
};

fn invalid() -> &'static str {
    tr!("用途记录格式异常或包含重复路径，已保留原文件")
}
fn conflict() -> &'static str {
    tr!("此目录的用途已更改，请刷新后重试")
}
fn limit() -> &'static str {
    tr!("用途记录已超过容量限制，已保留原文件")
}
type Rows = BTreeMap<String, Vec<String>>;

/// Run on a worker. `expected` is the displayed user correction, never a
/// machine-generated label. A missing `next` removes only this correction.
pub fn save_correction(
    item: &Entry,
    expected: Option<&str>,
    next: Option<&str>,
) -> Result<Labels, String> {
    let dir = directory().ok_or(tr!("配置目录不可用"))?;
    save_at(&dir, item, expected, next)
}

// WPF writes directly to this file. Deny writes while preparing the update;
// the temporary name serializes Rust writers through the final rename.
fn open_rows(path: &Path) -> Result<(Rows, Option<File>), String> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok((Rows::new(), None)),
        Ok(meta) if meta.is_file() && !scan::is_link(&meta) => {
            if meta.len() > MAX_BYTES {
                return Err(limit().into());
            }
        }
        _ => return Err(tr!("无法读取用途记录，已保留原文件").into()),
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
    }
    let file = options
        .open(path)
        .map_err(|_| tr!("用途记录正在使用或无法读取"))?;
    let mut bytes = Vec::new();
    (&file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| tr!("无法读取用途记录"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(limit().into());
    }
    let rows: Rows = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|_| invalid())?;
    if rows.len() > MAX_ROWS {
        return Err(limit().into());
    }
    Ok((rows, Some(file)))
}

fn change_row(
    rows: &mut Rows,
    path: &str,
    expected: Option<&str>,
    next: Option<&str>,
) -> Result<(), String> {
    let target = normalized(path).ok_or(tr!("此路径无法保存用途"))?;
    let mut existing = None;
    let mut seen = HashSet::with_capacity(rows.len());
    for (name, row) in rows.iter() {
        let key = normalized(name).ok_or(invalid())?;
        if row.len() < 2 || row[1].trim().is_empty() || normalized(&row[0]).as_ref() != Some(&key) {
            return Err(invalid().into());
        }
        if key == target {
            existing = Some(name.clone());
        }
        if !seen.insert(key) {
            return Err(invalid().into());
        }
    }
    let current = existing.as_ref().map(|name| rows[name][1].trim());
    if current != expected {
        return Err(conflict().into());
    }
    match (existing, next) {
        (Some(name), Some(text)) => {
            // Keep the original spelling, category and any newer WPF fields.
            rows.get_mut(&name).ok_or(conflict())?[1] = text.into();
        }
        (Some(name), None) => {
            rows.remove(&name);
        }
        (None, Some(text)) => {
            if rows.len() >= MAX_ROWS {
                return Err(limit().into());
            }
            let name = path
                .strip_prefix(r"\\?\")
                .unwrap_or(path)
                .trim_end_matches(['/', '\\'])
                .replace('/', "\\");
            rows.insert(name.clone(), vec![name, text.into(), text.into()]);
        }
        (None, None) => return Err(tr!("此目录没有手动用途").into()),
    }
    Ok(())
}

fn save_at(
    dir: &Path,
    item: &Entry,
    expected: Option<&str>,
    next: Option<&str>,
) -> Result<Labels, String> {
    let path = item.path.to_str().ok_or(tr!("无法保存此路径的用途"))?;
    let parent = item
        .path
        .parent()
        .ok_or(tr!("请选择磁盘根目录以外的文件夹"))?;
    if !item.is_dir
        || !item.complete
        || item.advice == Advice::Protected
        || normalized(path).is_none()
        || model::analyze(item).1 == Advice::Protected
    {
        return Err(tr!("此目录受保护、未扫描完整或路径无效").into());
    }
    let next = next.map(str::trim);
    if next.is_some_and(|text| !valid_legacy_purpose(text)) {
        return Err(tr!("请输入 2 至 48 字的用途名称，不含路径、操作指令或敏感信息").into());
    }
    scan::open_root(&item.path).map_err(|_| tr!("目录已变更或不可读，请刷新后重试"))?;
    fs::create_dir_all(dir).map_err(|_| tr!("无法创建配置目录"))?;
    scan::open_root(dir).map_err(|_| tr!("配置目录不可用"))?;
    let file = dir.join(PURPOSE_FILE);
    let temp = file.with_extension("json.tmp");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_DELETE);
    }
    let mut output = options.open(&temp).map_err(|err| match err.kind() {
        io::ErrorKind::AlreadyExists => tr!("用途记录存在未完成的更改，请稍后重试"),
        _ => tr!("无法创建用途临时文件"),
    })?;
    let result = (|| -> Result<(), String> {
        let (mut rows, source) = open_rows(&file)?;
        change_row(&mut rows, path, expected, next)?;
        let bytes = serde_json::to_vec(&rows).map_err(|_| tr!("无法生成用途记录"))?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(limit().into());
        }
        output
            .write_all(&bytes)
            .and_then(|_| output.sync_all())
            .map_err(|_| tr!("无法写入用途记录"))?;
        let keep = KeepList::open(dir.join("keep-list.json"))?;
        if keep.covers(&item.path) {
            return Err(tr!("目录已受白名单保护，请刷新后重试").into());
        }
        if source.is_none() && file.try_exists().map_err(|_| tr!("无法核对用途记录"))? {
            return Err(conflict().into());
        }
        drop(source);
        fs::rename(&temp, &file).map_err(|_| tr!("无法保存用途记录，请稍后重试"))?;
        Ok(())
    })();
    drop(output);
    if let Err(message) = result {
        let _ = fs::remove_file(&temp);
        return Err(message);
    }
    Ok(Labels::load_at(dir, parent, SystemTime::now()))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{
        legacy::{Source, read},
        model::Kind,
    };
    use serde_json::json;

    struct Fixture {
        dir: std::path::PathBuf,
        item: Entry,
        drive: String,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("purpose-edit-{}-{tag}", std::process::id()));
            let path = dir.join("Studio");
            fs::create_dir(&dir).unwrap();
            fs::create_dir(&path).unwrap();
            let item = Entry {
                path,
                name: "Studio".into(),
                is_dir: true,
                size: 1,
                complete: true,
                modified: Some(SystemTime::UNIX_EPOCH),
                kind: Kind::Other,
                advice: Advice::Review,
            };
            let drive = normalized(dir.to_str().unwrap()).unwrap()[..1].to_ascii_uppercase();
            Self { dir, item, drive }
        }

        fn snapshot(&self) -> std::path::PathBuf {
            self.dir
                .join(format!("virtual-classify-{}.json", self.drive))
        }

        fn save(&self, expected: Option<&str>, next: Option<&str>) -> Result<Labels, String> {
            save_at(&self.dir, &self.item, expected, next)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in [PURPOSE_FILE, "folder-purpose.json.tmp", "keep-list.json"] {
                let _ = fs::remove_file(self.dir.join(name));
            }
            let _ = fs::remove_file(self.snapshot());
            let _ = fs::remove_dir(&self.item.path);
            let _ = fs::remove_dir(&self.dir);
        }
    }

    #[test]
    fn editing_a_wpf_label_preserves_other_rows_and_reset_restores_classification() {
        let f = Fixture::new("restore");
        let path = f.item.path.to_str().unwrap();
        let file = f.dir.join(PURPOSE_FILE);
        let other = json!(["Q:/Elsewhere", "其他项目", "资料"]);
        let data = json!({(path): [path, "原用途", "原分类", "扩展字段"], "Q:/Elsewhere": other});
        fs::write(&file, format!("\u{feff}{data}")).unwrap();
        let snap = json!({"Version":1,"Drive":format!("{}:\\", f.drive),
            "SavedAtUtc":chrono::Utc::now().to_rfc3339(),
            "Categories":[{"Id":"media","Name":"影音素材","Enabled":true}],
            "Entries":{(path):{"c":"media"}}});
        fs::write(f.snapshot(), snap.to_string()).unwrap();
        let keep = KeepList::default();
        let changed = f.save(Some("原用途"), Some(" 摄影素材 ")).unwrap();
        assert_eq!(changed.find(&f.item, &keep).unwrap().text, "摄影素材");
        let rows = read(&file).unwrap();
        assert_eq!(rows[path], json!([path, "摄影素材", "原分类", "扩展字段"]));
        assert_eq!(rows["Q:/Elsewhere"], other);
        let reset = f.save(Some("摄影素材"), None).unwrap();
        assert_eq!(reset.find(&f.item, &keep).unwrap().source, Source::Category);
        assert_eq!(read(&file).unwrap(), json!({"Q:/Elsewhere":other}));
        assert_eq!(read(&f.snapshot()).unwrap(), snap);
    }

    #[test]
    fn stale_windows_and_another_writers_temp_cannot_replace_a_newer_value() {
        let f = Fixture::new("stale");
        let file = f.dir.join(PURPOSE_FILE);
        let path = f.item.path.to_str().unwrap();
        f.save(None, Some("手工记录")).unwrap();
        assert_eq!(
            read(&file).unwrap()[path],
            json!([path, "手工记录", "手工记录"])
        );
        let original = fs::read(&file).unwrap();
        assert!(f.save(None, Some("过时新增")).is_err());
        assert!(f.save(Some("原记录"), None).is_err());
        let temp = file.with_extension("json.tmp");
        fs::write(&temp, "other").unwrap();
        assert!(f.save(Some("手工记录"), Some("其他用途")).is_err());
        assert_eq!(fs::read_to_string(temp).unwrap(), "other");
        assert_eq!(fs::read(&file).unwrap(), original);
    }

    #[test]
    fn malformed_or_ambiguous_records_are_preserved() {
        let f = Fixture::new("malformed");
        let file = f.dir.join(PURPOSE_FILE);
        for data in [
            "{",
            "[]",
            r#"{"Q:/App":["Q:/Other","素材"]}"#,
            r#"{"Q:/App":["Q:/App","素材"],"q:/app":["q:/app","开发"]}"#,
        ] {
            fs::write(&file, data).unwrap();
            assert!(f.save(None, Some("编辑工具")).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), data);
            assert!(!file.with_extension("json.tmp").exists());
        }
        File::create(&file).unwrap().set_len(MAX_BYTES + 1).unwrap();
        assert!(f.save(None, Some("编辑工具")).is_err());
        assert_eq!(fs::metadata(file).unwrap().len(), MAX_BYTES + 1);
    }

    #[test]
    fn rejects_invalid_text_and_protected_or_incomplete_folders() {
        let mut f = Fixture::new("guard");
        for text in ["  ", "建议立即删除", "D:\\data", "上传密钥"] {
            assert!(f.save(None, Some(text)).is_err());
        }
        f.item.complete = false;
        assert!(f.save(None, Some("图形工具")).is_err());
        f.item.complete = true;
        f.item.advice = Advice::Protected;
        assert!(f.save(None, Some("图形工具")).is_err());
        f.item.advice = Advice::Review;
        let keep = json!([{"Path":f.item.path.join("Important")}]);
        fs::write(f.dir.join("keep-list.json"), keep.to_string()).unwrap();
        assert!(f.save(None, Some("图形工具")).is_err());
        assert!(!f.dir.join(PURPOSE_FILE).exists());
        assert!(!f.dir.join("folder-purpose.json.tmp").exists());
    }
}
