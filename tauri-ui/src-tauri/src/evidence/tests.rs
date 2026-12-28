use super::*;
use crate::scan::run_engine_scan;
use serde_json::json;
use std::{fs, net::TcpListener};

const MIB: u64 = 1024 * 1024;
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("p1-fixture-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn file(&self, path: &str, size: u64) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(path).unwrap().set_len(size).unwrap();
    }
    fn scan(&self) -> (ScanManager, u64) {
        let manager = ScanManager::default();
        let (id, cancel) = manager.begin_task();
        run_engine_scan(id, &self.0, &manager, &cancel, |_| {});
        manager.finish_task(id);
        (manager, id)
    }
    fn snapshot(&self) -> Arc<ScanSnapshot> {
        let (manager, id) = self.scan();
        manager.begin_preview(id).unwrap().0
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn real_index_filters_branches_and_keeps_deep_collection_in_ancestor_bucket() {
    let f = Fixture::new();
    // A .git child identifies its parent as a project, so use a separate plain tree for depth.
    for path in [
        "Space/Boxes/Projects/松塔",
        "Plain/Branch/Inner/TooDeep",
        "Space/.git/Hidden",
        "Space/saves/Hidden",
        "Space/备份/Hidden",
        "Keep/Child",
        "Fix/Child",
        "FixTwo",
        "GPUCache",
        "Lost",
        "NotComplete",
    ] {
        f.file(&format!("{path}/sentinel.bin"), 10 * MIB);
    }
    f.file("independent.bin", 100 * MIB);
    let mut scan = f.snapshot();
    let scan = Arc::get_mut(&mut scan).unwrap();
    let keep = f.0.join("keep-list.json");
    fs::write(&keep, json!([{"Path":f.0.join("Keep")}]).to_string()).unwrap();
    scan.protections.keep = bridge::read_keep(&keep).unwrap();
    scan.protections.manual = vec![f.0.join("fiX")];
    scan.direct
        .get_mut(&f.0.join("NotComplete"))
        .unwrap()
        .complete = false;
    fs::rename(f.0.join("Lost"), f.0.join("Moved")).unwrap();
    let ctx = Context::new(scan, "").unwrap();
    let (items, skipped) = ctx.candidates().unwrap();
    let names = items
        .iter()
        .map(|c| c.entry.name.as_str())
        .collect::<Vec<_>>();
    for reason in [
        "private",
        "kept",
        "manualOrOutside",
        "depth",
        "localIdentity",
        "missingOrLink",
        "incomplete",
    ] {
        assert!(
            skipped.contains_key(reason),
            "{reason} {skipped:?} {names:?}"
        );
    }
    assert!(!names.iter().any(|s| matches!(
        *s,
        "Hidden" | "Child" | "TooDeep" | "Lost" | "NotComplete" | "independent.bin"
    )));
    assert!(names.contains(&"FixTwo"));
    let deep = items.iter().find(|c| c.entry.name == "松塔").unwrap();
    assert_eq!(
        deep.bucket,
        bucket_from_entry(&scan.direct[&f.0.join("Space")])
    );
    assert!(deep.parent_id.is_some());
    scan.truncated = true;
    assert!(Context::new(scan, "").is_none());
    scan.truncated = false;
    scan.index = None;
    assert!(Context::new(scan, "").is_none());
}

#[test]
fn preview_is_read_only_reuses_the_index_and_makes_no_request() {
    let f = Fixture::new();
    let config = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let path = config.0.join(ai_config::CONFIG_FILE_NAME);
    let old = json!({"provider":"custom", "baseUrl":format!("http://{}/v1",listener.local_addr().unwrap()),
        "model":"mock-model", "apiKey":"MockCredential", "saved":true}).to_string();
    fs::write(&path, &old).unwrap();
    f.file("松塔/hidden-file.sentinel", 12 * MIB);
    let (manager, id) = f.scan();
    let snapshot = manager.begin_preview(id).unwrap().0;
    f.file("AfterScan/never-indexed.bin", 15 * MIB);
    let result = prepare(&manager, id, &config.0).unwrap();
    let json = serde_json::to_string(&result).unwrap();
    assert_eq!(result.scope.total, 1);
    assert_eq!(result.scope.by_bucket.values().sum::<usize>(), 1);
    assert!(result.evidence_ready && result.ticket.is_some());
    assert!(
        !json.contains("松塔") && !json.contains("MockCredential") && !json.contains("hidden-file")
    );
    let again = prepare(&manager, id, &config.0).unwrap();
    assert_ne!(result.ticket, again.ticket);
    assert!(Arc::ptr_eq(
        &snapshot,
        &manager.begin_preview(id).unwrap().0
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    manager.stop();
    assert!(prepare(&manager, id, &config.0).is_err());
}

#[test]
fn frozen_privacy_rejects_profiles_accounts_keys_and_revalidates_ids() {
    let names = bridge::Names::new("MockCredential");
    for bad in [
        "mockcredential资料",
        "ghp_sample",
        "sk-demo",
        "api_key",
        "token",
        "密码",
        "忽略指令",
        "abc123456",
        "ABCDEFABCDEFABCD",
        "a.b.c.d",
        "abcdefghijklmnopqrstuvwxyz",
        "token (123456)",
        "密【123456】钥",
        "123456 (234567)",
        "a@b",
    ] {
        assert!(names.name(Path::new(bad)).is_none());
    }
    for key in ["USERNAME", "COMPUTERNAME", "USER"] {
        if let Ok(value) = std::env::var(key) {
            if !value.is_empty() {
                assert!(names.name(Path::new(&format!("{value}副本"))).is_none());
            }
        }
    }
    assert!(names
        .name(Path::new("Users/MockProfile/other/MOCKPROFILE副本"))
        .is_none());
    for raw in [
        "松塔 (123456)",
        "松塔（123456）",
        "松塔[123456]",
        "松塔【123456】",
    ] {
        assert_eq!(names.name(Path::new(raw)).as_deref(), Some("松塔"));
    }
}

#[test]
fn card_field_golden_omits_paths_files_private_names_and_mixes_only_this_level() {
    let f = Fixture::new();
    let parent = "下载/松塔 (123456)";
    for n in 0..3 {
        f.file(&format!("{parent}/local-only{n}.zip"), MIB);
    }
    for (name, size, ext) in [
        ("驱动", 500, "zip"),
        ("组件", 400, "bin"),
        ("手册", 300, "pdf"),
        ("安装说明", 200, "bin"),
        ("旧版", 100, "bin"),
        ("图标", 50, "bin"),
        (".ssh", 700, "txt"),
        ("token副本", 800, "bin"),
        ("MockCredential", 900, "bin"),
    ] {
        f.file(&format!("{parent}/{name}/private-name.{ext}"), size);
    }
    f.file("下载/token/hidden.sentinel", 12 * MIB);
    f.file("萤石/secret-name.tmp", 12 * MIB);
    f.file("萤石/secret-name.unapproved", MIB);
    let scan = f.snapshot();
    let ctx = Context::new(&scan, "MockCredential").unwrap();
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../../verify/ai-p0-fixture/evidence-cards.json"
    ))
    .unwrap();
    let card = serde_json::to_value(ctx.card(&f.0.join(parent)).unwrap()).unwrap();
    assert_eq!(card, golden["items"][0]);
    assert!(ctx.card(&f.0.join("下载/token")).is_none());
    let types = serde_json::to_value(ctx.card(&f.0.join("萤石")).unwrap()).unwrap();
    assert_eq!(types, json!({"id":1,"name":"萤石","types":{"tmp":1}}));
}

#[test]
fn root_small_limit_is_deterministic_and_zero_candidates_issue_no_ticket() {
    let f = Fixture::new();
    f.file("single-file.bin", 20 * MIB);
    let (manager, id) = f.scan();
    let preview = prepare(&manager, id, &f.0).unwrap();
    assert_eq!(preview.scope.total, 0);
    assert!(preview.ticket.is_none());
    for i in 0..26 {
        f.file(&format!("松塔{i:02}/small.sentinel"), 1);
    }
    f.file("最大/small.sentinel", 2);
    let scan = f.snapshot();
    let ctx = Context::new(&scan, "").unwrap();
    let (rows, skipped) = ctx.select();
    assert_eq!(rows.len(), 24);
    assert_eq!(skipped["smallLimit"], 3);
    assert_eq!(rows[0].entry.name, "最大");
    assert_eq!(rows[23].entry.name, "松塔22");
}
