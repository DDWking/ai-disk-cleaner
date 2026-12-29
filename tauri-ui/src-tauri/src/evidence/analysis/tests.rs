use super::*;
use crate::scan::run_engine_scan;
use serde_json::{json, Value};
use std::{
    sync::{atomic::AtomicUsize, Barrier},
    time::Duration,
};

struct Fixture {
    root: PathBuf,
    config: PathBuf,
    manager: ScanManager,
    scan: u64,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.manager.stop();
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(&self.config);
    }
}
impl Fixture {
    fn new(count: usize) -> Self {
        let root = std::env::temp_dir().join(format!("p2-{}", Uuid::new_v4()));
        let config = root.with_extension("config");
        fs::create_dir_all(&root).unwrap();
        for n in 0..count {
            let path = root.join(format!("松塔{n:03}"));
            fs::create_dir_all(&path).unwrap();
            fs::File::create_new(path.join("never-send.sentinel"))
                .unwrap()
                .set_len(11 * 1024 * 1024)
                .unwrap();
        }
        let mut f = Self {
            root,
            config,
            manager: ScanManager::default(),
            scan: 0,
        };
        f.configure(3100);
        f.rescan();
        f
    }
    fn configure(&self, port: u16) {
        ai_config::save_to_dir(
            &self.config,
            &AiConfig {
                provider: "custom".into(),
                model: "offline".into(),
                base_url: format!("http://127.0.0.1:{port}/v1"),
                api_key: "MockCredential".into(),
                saved: true,
                ..Default::default()
            },
        )
        .unwrap();
        self.manager.invalidate_preview();
    }
    fn rescan(&mut self) {
        self.manager = ScanManager::default();
        let (scan, stop) = self.manager.begin_task();
        run_engine_scan(scan, &self.root, &self.manager, &stop, |_| {});
        self.manager.finish_task(scan);
        self.scan = scan;
    }
    fn preview(&self) -> Preview {
        prepare(&self.manager, self.scan, &self.config).unwrap()
    }
    fn launch(&self, mode: Mode, execute: Execute) -> Job {
        self.with_ticket(&self.preview().ticket.unwrap(), mode, execute, 2)
            .unwrap()
    }
    fn with_ticket(
        &self,
        ticket: &str,
        mode: Mode,
        execute: Execute,
        limit: usize,
    ) -> Result<Job, String> {
        let (tx, rx) = mpsc::channel();
        let id = start(
            &self.manager,
            self.config.clone(),
            ticket,
            mode,
            Arc::new(move |e| {
                let _ = tx.send(e);
            }),
            execute,
            limit,
        )?;
        Ok(Job {
            live: self.manager.job(&id)?,
            rx,
            seq: 0,
            id,
        })
    }
    fn page(&self, id: &str) -> Result<Value, String> {
        published::items(
            &self.config,
            self.manager.active_snapshot()?,
            id,
            None,
            None,
        )
        .map(|page| json!(page))
    }
}
struct Job {
    live: Arc<Live>,
    rx: mpsc::Receiver<Event>,
    seq: u64,
    id: String,
}
impl Job {
    fn until(&mut self, want: Phase) -> Event {
        loop {
            let e = self.rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(e.seq, self.seq + 1);
            self.seq = e.seq;
            assert_eq!(e.job_id, self.id);
            let p = &e.payload;
            assert_eq!(p.total, p.checked + p.failed + p.not_started + p.checking);
            if e.phase != Phase::Published {
                assert!(p.percent <= 95);
                let text = serde_json::to_string(&e).unwrap();
                assert!(
                    !text.contains("publicationId")
                        && !text.contains("purpose")
                        && !text.contains("summary")
                        && !text.contains("MockCredential")
                );
            }
            if e.phase == want {
                return e;
            }
            assert!(!e.phase.terminal(), "{:?} {:?}", e.phase, e.payload.error);
        }
    }
}
fn cards(v: &Value) -> Vec<Value> {
    let s = v["messages"][1]["content"].as_str().unwrap();
    assert!(
        !s.contains("never-send")
            && !s.contains("MockCredential")
            && !s.contains("path")
            && !s.contains("bytes")
    );
    serde_json::from_str::<Value>(s).unwrap()["items"]
        .as_array()
        .unwrap()
        .clone()
}
fn answer(c: &Value) -> Value {
    json!({"id":c["id"],"purpose":"工具资料集合","advice":"review","reason":"名称提示资料集合","impact":"可能失去资料","evidenceRefs":["name"]})
}
fn envelope(items: Vec<Value>) -> Value {
    json!({"choices":[{"finish_reason":"stop","message":{"content":json!({"items":items}).to_string()}}],"usage":{"prompt_tokens":9,"completion_tokens":6,"total_tokens":15}})
}
fn good(v: &Value) -> Value {
    envelope(cards(v).iter().rev().map(answer).collect())
}
fn complete() -> Execute {
    Arc::new(|_, v| Ok(good(v)))
}
fn gate() -> (Execute, mpsc::Receiver<()>, Arc<Barrier>) {
    let (tx, rx) = mpsc::channel();
    let barrier = Arc::new(Barrier::new(2));
    let hold = barrier.clone();
    (
        Arc::new(move |_, v| {
            tx.send(()).unwrap();
            hold.wait();
            Ok(good(v))
        }),
        rx,
        barrier,
    )
}
#[test]
fn thirteen_batch_12_plus_1_missing_one_restart_retry_only_one_and_publish_once() {
    let mut f = Fixture::new(13);
    let (tx, rx) = mpsc::channel();
    let mut job = f.launch(
        Mode::New,
        Arc::new(move |_, v| {
            let batch = cards(v);
            tx.send(batch.len()).unwrap();
            Ok(envelope(
                batch
                    .iter()
                    .filter(|r| r["name"] != "松塔012")
                    .map(answer)
                    .collect(),
            ))
        }),
    );
    let e = job.until(Phase::Incomplete);
    let p = e.payload;
    assert_eq!(
        (p.total, p.checked, p.saved, p.failed, p.usage.total_tokens),
        (13, 12, Some(12), 1, 30)
    );
    let mut sizes: Vec<_> = rx.try_iter().collect();
    sizes.sort();
    assert_eq!(sizes, [1, 12]);
    assert!(f.page(&job.id).is_err());
    let dir = directory(&f.config);
    let path = fs::read_dir(dir.join("checkpoints"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!String::from_utf8_lossy(&fs::read(path).unwrap()).contains("松塔"));
    f.rescan();
    let preview = f.preview();
    assert!(preview.publications.is_empty() && preview.recovery.is_some());
    let mut recovered = f.launch(
        Mode::RetryFailed,
        Arc::new(|_, v| {
            let items = cards(v);
            assert_eq!(items.len(), 1);
            assert_eq!(items[0]["name"], "松塔012");
            Ok(good(v))
        }),
    );
    let p = recovered.until(Phase::Published).payload;
    assert_eq!((p.checked, p.percent, p.usage.requests), (13, 100, 3));
    assert!(recovered.live.control(Action::Retry).is_err());
    let page = f.page(&recovered.id).unwrap();
    let rows = page["items"].as_array().unwrap();
    assert_eq!(rows.len(), 13);
    assert!(rows.iter().all(|row| row["selected"] == false));
    f.rescan();
    let history = f.preview();
    assert!(history.recovery.is_none());
    assert_eq!(history.publications.len(), 1);
    assert_eq!(history.publications[0].publication_id, recovered.id);
}
#[test]
fn malformed_duplicate_foreign_truncated_sensitive_and_incomplete_rows_are_isolated() {
    let f = Fixture::new(3);
    let mut j = f.launch(
        Mode::New,
        Arc::new(|_, v| {
            let c = cards(v);
            Ok(envelope(vec![
                answer(&c[1]),
                answer(&c[1]),
                answer(&c[0]),
                answer(&json!({"id":999})),
            ]))
        }),
    );
    let p = j.until(Phase::Incomplete).payload;
    assert_eq!((p.checked, p.failed), (1, 2));
    let cfg = ai_config::read_for_prepare(&f.config).unwrap();
    let scan = f.manager.active_snapshot().unwrap();
    let (items, _) = Context::new(&scan, &cfg.api_key)
        .unwrap()
        .candidates()
        .unwrap();
    let scope = Prepared {
        ticket: String::new(),
        issued: std::time::Instant::now(),
        snapshot: scan,
        policy: "test",
        config_digest: [0; 32],
        items,
    };
    let c = scope.items[0].card.clone();
    let base = answer(&json!(c));
    let parse = |v: Value| wire::parse(&v, std::slice::from_ref(&c), &[0], &scope, &cfg).remove(0);
    assert!(parse(envelope(vec![base.clone()])).is_ok());
    for patch in [
        json!({"kind":null}),
        json!({"kind":"other"}),
        json!({"advice":"clean"}),
        json!({"impact":"可释放2GB"}),
        json!({"impact":"直接删除"}),
        json!({"reason":"MockCredential"}),
        json!({"reason":"密码凭证"}),
        json!({"purpose":"很".repeat(25)}),
        json!({"evidenceRefs":["mix"]}),
        json!({"evidenceRefs":["name","name"]}),
        json!({"selected":false}),
        json!({"status":"insufficient"}),
        json!({"id":88}),
    ] {
        let mut row = base.clone();
        row.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert!(parse(envelope(vec![row])).is_err(), "{patch}");
    }
    for bad in [
        "{",
        "[]",
        "{\"items\":[],\"extra\":1}",
        "{\"items\":[{\"id\":1,\"purpose\":\"用途\"}]}",
    ] {
        let mut v = envelope(vec![]);
        v["choices"][0]["message"]["content"] = json!(bad);
        assert!(parse(v).is_err())
    }
    let mut v = envelope(vec![base]);
    v["choices"][0]["finish_reason"] = json!("length");
    assert!(parse(v).is_err());
}
#[test]
fn insufficient_is_checked_but_generates_no_card() {
    let f = Fixture::new(1);
    let mut j = f.launch(
        Mode::New,
        Arc::new(|_, v| {
            Ok(envelope(vec![
                json!({"id":cards(v)[0]["id"],"status":"insufficient"}),
            ]))
        }),
    );
    let e = j.until(Phase::Published);
    assert_eq!(json!(e)["payload"]["summary"]["insufficient"], 1);
    assert_eq!(f.page(&j.id).unwrap()["items"], json!([]));
}
#[test]
fn paused_final_response_saved_and_frozen_until_explicit_resume() {
    let f = Fixture::new(1);
    let (execute, rx, hold) = gate();
    let mut j = f.launch(Mode::New, execute);
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    j.live.control(Action::Pause).unwrap();
    hold.wait();
    let p = j.until(Phase::Paused).payload;
    assert_eq!((p.checked, p.percent, p.saved), (1, 0, Some(1)));
    assert!(f.page(&j.id).is_err());
    j.live.control(Action::Resume).unwrap();
    assert_eq!(j.until(Phase::Published).payload.usage.requests, 1);
}
#[test]
fn cancel_discards_draft_and_late_response_only_counts_usage() {
    let f = Fixture::new(1);
    let (execute, rx, hold) = gate();
    let mut j = f.launch(Mode::New, execute);
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    j.live.control(Action::Cancel).unwrap();
    hold.wait();
    let p = j.until(Phase::Cancelled).payload;
    assert_eq!((p.checked, p.saved, p.usage.total_tokens), (0, None, 15));
    assert!(f.page(&j.id).is_err());
    assert!(f.preview().recovery.is_none());
    assert_eq!(
        f.launch(Mode::New, complete())
            .until(Phase::Published)
            .payload
            .cached,
        0
    );
}
#[test]
fn single_use_ticket_cache_hit_endpoint_separation_and_refresh_does_not_replace_old_report() {
    let f = Fixture::new(2);
    let ticket = f.preview().ticket.unwrap();
    let mut j = f.with_ticket(&ticket, Mode::New, complete(), 2).unwrap();
    j.until(Phase::Published);
    assert!(f.with_ticket(&ticket, Mode::New, complete(), 2).is_err());
    let mut cached = f.launch(Mode::New, Arc::new(|_, _| panic!("unexpected network")));
    let p = cached.until(Phase::Published).payload;
    assert_eq!((p.cached, p.usage.requests), (2, 0));
    let mut refresh = f.launch(Mode::Refresh, Arc::new(|_, _| Err("限流".into())));
    assert_eq!(refresh.until(Phase::Incomplete).payload.failed, 2);
    assert_eq!(f.preview().publications.len(), 2);
    assert!(f.page(&j.id).is_ok() && f.page(&refresh.id).is_err());
    f.configure(3101);
    assert!(f.page(&j.id).is_err());
    let p = f
        .launch(Mode::New, complete())
        .until(Phase::Published)
        .payload;
    assert_eq!((p.cached, p.usage.requests), (0, 1));
}
#[test]
fn network_error_stops_dispatch_resume_and_retry_have_disjoint_targets() {
    let f = Fixture::new(37);
    let count = Arc::new(AtomicUsize::new(0));
    let n = count.clone();
    let ticket = f.preview().ticket.unwrap();
    let mut job = f
        .with_ticket(
            &ticket,
            Mode::New,
            Arc::new(move |_, v| {
                let attempt = n.fetch_add(1, Ordering::SeqCst);
                let batch = cards(v);
                match attempt {
                    0 => return Err("服务繁忙".into()),
                    1..=3 => assert!(batch
                        .iter()
                        .all(|c| c["name"].as_str().unwrap() >= "松塔012")),
                    4 => assert!(batch
                        .iter()
                        .all(|c| c["name"].as_str().unwrap() < "松塔012")),
                    _ => panic!(),
                }
                Ok(good(v))
            }),
            1,
        )
        .unwrap();
    let p = job.until(Phase::Incomplete).payload;
    assert_eq!((p.failed, p.not_started), (12, 25));
    job.live.control(Action::Resume).unwrap();
    let p = job.until(Phase::Incomplete).payload;
    assert_eq!((p.checked, p.failed), (25, 12));
    job.live.control(Action::Retry).unwrap();
    assert_eq!(job.until(Phase::Published).payload.checked, 37);
    assert_eq!(count.load(Ordering::SeqCst), 5);
}
#[test]
fn failed_publication_retries_local_save_only_and_unwritable_checkpoint_never_claims_saved() {
    let f = Fixture::new(1);
    let dir = directory(&f.config);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("checkpoints"), b"blocked").unwrap();
    fs::write(dir.join("published"), b"blocked").unwrap();
    let mut j = f.launch(Mode::New, complete());
    let p = j.until(Phase::SaveFailed).payload;
    assert_eq!(
        (p.percent, p.saved, p.storage_warning.as_deref()),
        (95, None, Some(UNSAVED))
    );
    assert!(f.page(&j.id).is_err());
    fs::remove_file(dir.join("published")).unwrap();
    j.live.control(Action::Retry).unwrap();
    let p = j.until(Phase::Published).payload;
    assert_eq!(p.usage.requests, 1);
}
#[test]
fn replaced_directory_blocks_publication_and_cache_reuse() {
    let mut f = Fixture::new(1);
    let (execute, rx, hold) = gate();
    let mut j = f.launch(Mode::New, execute);
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let path = f.root.join("松塔000");
    let old = f.config.join("old");
    fs::rename(&path, &old).unwrap();
    fs::create_dir(&path).unwrap();
    fs::copy(
        old.join("never-send.sentinel"),
        path.join("never-send.sentinel"),
    )
    .unwrap();
    hold.wait();
    j.until(Phase::Invalidated);
    assert!(f.page(&j.id).is_err());
    f.rescan();
    assert_eq!(
        f.launch(Mode::New, complete())
            .until(Phase::Published)
            .payload
            .cached,
        0
    );
}

#[test]
fn expired_and_superseded_tickets_never_issue_a_request() {
    let f = Fixture::new(1);
    let expired = f.preview().ticket.unwrap();
    f.manager.expire_ticket();
    assert!(
        matches!(f.with_ticket(&expired,Mode::New,complete(),2),Err(s) if s.contains("已过期"))
    );
    let revoked = f.preview().ticket.unwrap();
    f.manager.begin_task();
    assert!(f.with_ticket(&revoked, Mode::New, complete(), 2).is_err());
}
#[test]
fn deeper_card_is_charged_only_for_new_evidence_and_deep_cache_is_revalidated() {
    let mut f = Fixture::new(1);
    let path = f.root.join("松塔000");
    fs::File::create_new(path.join("sample.jpg"))
        .unwrap()
        .set_len(1024)
        .unwrap();
    fs::File::create_new(path.join("local.txt"))
        .unwrap()
        .set_len(1024)
        .unwrap();
    f.rescan();
    let n = Arc::new(AtomicUsize::new(0));
    let count = n.clone();
    let mut job = f.launch(
        Mode::New,
        Arc::new(move |_, v| {
            let c = cards(v);
            let mut row = answer(&c[0]);
            if count.fetch_add(1, Ordering::SeqCst) == 0 {
                assert!(c[0].get("types").is_none());
                row["purpose"] = json!("文件夹");
            } else {
                assert_eq!(c[0]["types"]["txt"], 1);
                row["evidenceRefs"] = json!(["types"])
            }
            Ok(envelope(vec![row]))
        }),
    );
    let p = job.until(Phase::Published).payload;
    assert_eq!((p.usage.requests, n.load(Ordering::SeqCst)), (2, 2));
    let item = &f.page(&job.id).unwrap()["items"][0];
    assert_eq!(item["evidenceRefs"], json!(["types"]));
    assert_eq!(item["source"], "ai");
    assert_eq!(item["refined"], true);
    let p = f
        .launch(Mode::New, complete())
        .until(Phase::Published)
        .payload;
    assert_eq!((p.cached, p.usage.requests), (1, 0));
    let item = &f.page(&p.published.unwrap().publication_id).unwrap()["items"][0];
    assert_eq!(item["source"], "cache");
    assert_eq!(item["evidenceRefs"], json!(["types"]));
}
#[test]
fn detail_cards_require_committed_scan_and_exact_relative_path() {
    let f = Fixture::new(2);
    let scan = f.manager.active_snapshot().unwrap();
    let relative = Path::new("松塔000");
    let path = scan.root.join(relative);
    let identity = stamp(&path).unwrap();
    let modified = fs::symlink_metadata(&path).unwrap().modified().unwrap();
    let lookup = |s, g, p: &Path| scan.detail_cards.read().unwrap().find(s, g, p, identity, modified);
    let (s, g) = (scan.scan_id, scan.generation);
    assert!(lookup(s, g, relative).is_none());
    let mut job = f.launch(Mode::New, complete());
    job.until(Phase::Published);
    let matched = lookup(s, g, relative).unwrap();
    assert_eq!(matched.publication_id, job.id);
    let page = f.page(&job.id).unwrap();
    let item = page["items"].as_array().unwrap().iter().find(|v| v["displayName"] == "松塔000").unwrap();
    assert_eq!(matched.object_id, item["objectId"]);
    assert_eq!(json!(matched)["verdict"], item["verdict"]);
    assert!(lookup(s+1, g, relative).is_none());
    assert!(lookup(s, g+1, relative).is_none());
    assert!(lookup(s, g, &Path::new("other").join(relative)).is_none());
    assert!(lookup(s, g, &relative.join(relative)).is_none());
    assert!(lookup(s, g, &relative.join("child")).is_none());
}

#[test]
fn paged_results_reject_cross_bucket_and_cross_version_cursors() {
    let f = Fixture::new(41);
    let mut j = f.launch(Mode::New, complete());
    j.until(Phase::Published);
    let page = f.page(&j.id).unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 40);
    let cursor = page["nextCursor"].as_str().unwrap().to_string();
    let read = |id: &str, bucket: Option<String>| {
        published::items(
            &f.config,
            f.manager.active_snapshot().unwrap(),
            id,
            bucket,
            Some(cursor.clone()),
        )
    };
    assert_eq!(
        json!(read(&j.id, None).unwrap())["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(read(&j.id, Some("data".into())).is_err());
    let mut other = f.launch(Mode::New, complete());
    other.until(Phase::Published);
    assert!(read(&other.id, None).is_err());
}
#[test]
fn scan_invalidation_stops_a_paused_worker_and_revokes_old_handle() {
    let f = Fixture::new(1);
    let (execute, rx, hold) = gate();
    let mut j = f.launch(Mode::New, execute);
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    j.live.control(Action::Pause).unwrap();
    hold.wait();
    j.until(Phase::Paused);
    f.manager.begin_task();
    j.until(Phase::Invalidated);
    assert!(f.manager.job(&j.id).is_err());
    assert!(j.live.control(Action::Resume).is_err());
}

#[test]
fn bounded_pool_drains_two_in_flight_then_resume_only_sends_the_rest() {
    let f = Fixture::new(25);
    let (tx, rx) = mpsc::channel();
    let hold = Arc::new(Barrier::new(3));
    let barrier = hold.clone();
    let mut j = f.launch(
        Mode::New,
        Arc::new(move |_, v| {
            let batch = cards(v);
            tx.send(batch.len()).unwrap();
            if batch.len() == 12 {
                barrier.wait();
            }
            Ok(good(v))
        }),
    );
    for _ in 0..2 {
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), 12)
    }
    j.live.control(Action::Pause).unwrap();
    hold.wait();
    let p = j.until(Phase::Paused).payload;
    assert_eq!(
        (p.checked, p.saved, p.not_started, p.usage.requests),
        (24, Some(24), 1, 2)
    );
    j.live.control(Action::Resume).unwrap();
    assert_eq!(j.until(Phase::Published).payload.usage.requests, 3);
    assert_eq!(rx.recv().unwrap(), 1);
}
#[test]
fn clearing_checkpoints_preserves_previous_publication_and_valid_hits() {
    let mut f = Fixture::new(2);
    let mut old = f.launch(Mode::New, complete());
    old.until(Phase::Published);
    let mut job = f.launch(Mode::Refresh, Arc::new(|_, _| Err("限流".into())));
    job.until(Phase::Incomplete);
    f.rescan();
    assert!(f.preview().recovery.is_some());
    f.manager.clear_drafts(&f.config).unwrap();
    assert!(f.preview().recovery.is_none());
    assert!(f.page(&old.id).is_ok());
    assert_eq!(
        f.launch(Mode::New, complete())
            .until(Phase::Published)
            .payload
            .cached,
        2
    );
}

#[test]
fn ask_requires_publication_scopes_body_and_discards_revoked_response() {
    let f = Fixture::new(2);
    let (scan, session) = f.manager.review_session().unwrap();
    let ask = |id: &str, object: &str, execute: Execute| {
        review::ask(
            &f.config,
            scan.clone(),
            &session,
            id,
            object,
            review::Question::Why,
            execute,
        )
    };
    assert!(ask("draft", "invalid", Arc::new(|_, _| panic!("unpublished"))).is_err());
    let mut job = f.launch(Mode::New, complete());
    job.until(Phase::Published);
    let page = f.page(&job.id).unwrap();
    let row = &page["items"][0];
    let object = row["objectId"].as_str().unwrap();
    let (scan, session) = f.manager.review_session().unwrap();
    let ask = |id: &str, execute: Execute| {
        review::ask(
            &f.config,
            scan.clone(),
            &session,
            &job.id,
            id,
            review::Question::Impact,
            execute,
        )
    };
    assert!(ask("foreign", Arc::new(|_, _| panic!("wrong card"))).is_err());
    let reply =
        json!({"choices":[{"finish_reason":"stop","message":{"content":"可能影响资料访问"}}]});
    let ok = reply.clone();
    let name = row["displayName"].clone();
    let response = ask(
        object,
        Arc::new(move |_, v| {
            let c = cards(v);
            assert_eq!(c, vec![json!({"name":name,"id":1})]);
            assert!(v.to_string().contains("处理后会怎样"));
            assert!(!v.to_string().contains("objectId"));
            Ok(ok.clone())
        }),
    )
    .unwrap();
    assert_eq!(response, "可能影响资料访问");
    assert_eq!(f.page(&job.id).unwrap(), page);
    let guard = session.clone();
    assert!(ask(
        object,
        Arc::new(move |_, _| {
            guard.revoke();
            Ok(reply.clone())
        })
    )
    .is_err());
}

#[test]
fn published_plan_rejects_protected_foreign_old_and_replaced_directories() {
    let f = Fixture::new(1);
    let mut job = f.launch(
        Mode::New,
        Arc::new(|_, v| {
            let mut a = answer(&cards(v)[0]);
            a["advice"] = json!("protected");
            Ok(envelope(vec![a]))
        }),
    );
    job.until(Phase::Published);
    let page = f.page(&job.id).unwrap();
    let id = page["items"][0]["objectId"].as_str().unwrap();
    let add = |version: &str, object: &str| {
        let (scan, session) = f.manager.review_session().unwrap();
        review::plan(
            &f.config,
            scan,
            &session,
            version,
            object,
            review::Edit::Add,
        )
        .map(|p| json!(p))
    };
    assert!(add(&job.id, "other").is_err());
    let denied = add(&job.id, id).unwrap();
    assert_eq!(denied["items"], json!([]));
    assert!(denied["notice"].is_string());
    let mut next = f.launch(Mode::New, complete());
    next.until(Phase::Published);
    assert!(add(&job.id, id).is_err());
    let latest = f.page(&next.id).unwrap();
    let id = latest["items"][0]["objectId"].as_str().unwrap();
    fs::rename(f.root.join("松塔000"), f.root.join("旧目录")).unwrap();
    fs::create_dir(f.root.join("松塔000")).unwrap();
    assert!(add(&next.id, id).is_err());
}

mod review_tree {
    use super::super::review::{Choices, Edit};
    use super::super::wire::Level;
    use super::*;
    #[test]
    fn outermost_only_keep_revokes_ancestor_and_local_protection_is_persisted() {
        let f = Fixture::new(2);
        let mut job = f.launch(Mode::New, super::super::tests::complete());
        job.until(Phase::Published);
        let mut v =
            published::load(&f.config, f.manager.active_snapshot().unwrap(), &job.id).unwrap();
        let outer = v.d.rows[0].object_id.clone();
        let inner = v.d.rows[1].object_id.clone();
        let nested = v.d.rows[0].path.join("子目录");
        v.d.rows[1].path = nested.clone();
        v.p.items[1].entry.path = nested;
        v.p.items[1].entry.size = 12;
        let mut choices = Choices::default();
        let mut edit = |id: &str, action| {
            json!(choices
                .edit(&v.d, &v.p, &[Some(Level::Suggested); 2], id, action)
                .unwrap())
        };
        assert_eq!(edit(&inner, Edit::Add)["bytes"], 12);
        let plan = edit(&outer, Edit::Add);
        assert_eq!(plan["bytes"], v.p.items[0].entry.size);
        assert_eq!(plan["items"].as_array().unwrap().len(), 1);
        assert_eq!(plan["covered"], json!([inner]));
        assert_eq!(edit(&inner, Edit::Keep)["bytes"], 0);
        assert_eq!(edit(&outer, Edit::Add)["bytes"], 0);
        assert!(edit(&inner, Edit::Unkeep)["items"] == json!([]));
        if let Status::Done {
            answer: Answer::Decision { advice, .. },
            ..
        } = &mut v.d.rows[1].status
        {
            *advice = Level::Protected;
        }
        published::stamp_sources(&mut v.d, &v.p);
        assert_eq!(published::levels(&v.d, &v.p)[0], Some(Level::Protected));
        let saved: Draft = serde_json::from_value(json!(v.d)).unwrap();
        assert_eq!(saved.rows[0].source, Some(published::Source::Local));
        assert_eq!(saved.rows[1].source, Some(published::Source::Ai));
    }
}

#[test]
fn abandon_failed_only_allowed_in_incomplete_converts_unresolved_to_insufficient_and_publishes() {
    // Running / Paused 状态均拒绝放弃（使用独立夹具，避免其有效响应污染下方用例的本地缓存）
    {
        let fg = Fixture::new(1);
        assert!(fg.manager.job("missing-job").is_err());
        let (exec_gate, gate_rx, gate_hold) = gate();
        let mut running_job = fg.launch(Mode::New, exec_gate);
        gate_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(running_job.live.control(Action::AbandonFailed).is_err());
        running_job.live.control(Action::Pause).unwrap();
        gate_hold.wait();
        running_job.until(Phase::Paused);
        assert!(running_job.live.control(Action::AbandonFailed).is_err());
        running_job.live.control(Action::Cancel).unwrap();
        running_job.until(Phase::Cancelled);
    }

    let f = Fixture::new(3);
    assert!(f.manager.job("missing-job").is_err());

    // 3 项中仅 1 项返回合格答复、2 项漏答失败 → 进入 Incomplete
    let reqs = Arc::new(AtomicUsize::new(0));
    let req_count = reqs.clone();
    let mut job = f.launch(
        Mode::New,
        Arc::new(move |_, v| {
            req_count.fetch_add(1, Ordering::SeqCst);
            let batch = cards(v);
            Ok(envelope(
                batch
                    .iter()
                    .filter(|r| r["name"] == "松塔000")
                    .map(answer)
                    .collect(),
            ))
        }),
    );
    let inc = job.until(Phase::Incomplete).payload;
    assert_eq!((inc.total, inc.checked, inc.failed), (3, 1, 2));
    let reqs_before_abandon = reqs.load(Ordering::SeqCst);

    // 首次调用成功，且立即将阶段置为 Saving；重复调用明确拒绝
    job.live.control(Action::AbandonFailed).unwrap();
    assert!(job.live.control(Action::AbandonFailed).is_err());

    let published = job.until(Phase::Published);
    assert_eq!(reqs.load(Ordering::SeqCst), reqs_before_abandon);
    assert_eq!(published.payload.percent, 100);
    let receipt = published.payload.published.as_ref().expect("published receipt");
    assert_eq!(receipt.scope_total, 3);
    let summary_json = json!(receipt.summary);
    assert_eq!(summary_json["review"], 1);
    assert_eq!(summary_json["insufficient"], 2);
    assert_eq!(summary_json["suggested"], 0);
    assert_eq!(summary_json["protected"], 0);
    assert_eq!(summary_json["selected"], 0);

    // 已发布后再次调用明确拒绝
    assert!(job.live.control(Action::AbandonFailed).is_err());

    // 仅合格项生成卡片，被跳过的 2 项不生成建议卡，且保留 abandon_reason 并不污染响应缓存
    let page = f.page(&job.id).unwrap();
    let rows = page["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["displayName"], "松塔000");
    assert_eq!(rows[0]["selected"], false);

    let loaded = published::load(&f.config, f.manager.active_snapshot().unwrap(), &job.id).unwrap();
    let abandoned_reasons: Vec<_> = loaded
        .d
        .rows
        .iter()
        .filter_map(|r| r.abandon_reason.as_deref())
        .collect();
    assert_eq!(abandoned_reasons, vec!["retry_exhausted", "retry_exhausted"]);

    // 下一轮新作业中，松塔000 命中缓存，被放弃的 2 项不命中缓存会重新请求
    let next_items = Arc::new(AtomicUsize::new(0));
    let next_items_c = next_items.clone();
    let mut next_job = f.launch(
        Mode::New,
        Arc::new(move |_, v| {
            let batch = cards(v);
            next_items_c.fetch_add(batch.len(), Ordering::SeqCst);
            Ok(good(v))
        }),
    );
    let next_p = next_job.until(Phase::Published).payload;
    assert_eq!((next_p.cached, next_items.load(Ordering::SeqCst)), (1, 2));
}

#[test]
fn abandon_failed_marks_network_failures_and_unstarted_items_as_insufficient() {
    let f = Fixture::new(15);
    let ticket = f.preview().ticket.unwrap();
    let mut job = f
        .with_ticket(
            &ticket,
            Mode::New,
            Arc::new(|_, _| Err("服务繁忙".into())),
            1,
        )
        .unwrap();
    let inc = job.until(Phase::Incomplete).payload;
    assert_eq!((inc.failed, inc.not_started), (12, 3));
    job.live.control(Action::AbandonFailed).unwrap();
    let pub_ev = job.until(Phase::Published);
    let receipt = pub_ev.payload.published.as_ref().unwrap();
    assert_eq!(receipt.scope_total, 15);
    assert_eq!(json!(receipt.summary)["insufficient"], 15);
    let loaded = published::load(&f.config, f.manager.active_snapshot().unwrap(), &job.id).unwrap();
    assert_eq!(
        loaded
            .d
            .rows
            .iter()
            .filter(|r| r.abandon_reason.as_deref() == Some("transport_failed"))
            .count(),
        12
    );
    assert_eq!(
        loaded
            .d
            .rows
            .iter()
            .filter(|r| r.abandon_reason.as_deref() == Some("retry_exhausted"))
            .count(),
        3
    );
}

mod share_projection {
    use super::super::published::{AttributionReason, AttributionStatus};
    use super::super::wire::{Abstention, Level};
    use super::*;
    use dashao_huo::model::Advice;

    fn decision_status(id: u32, advice: Level) -> Status {
        Status::Done {
            cached: false,
            answer: Answer::Decision {
                id,
                purpose: "测试用途".into(),
                advice,
                reason: "测试依据".into(),
                impact: "测试影响".into(),
                evidence_refs: vec!["name".into()],
                kind: None,
            },
        }
    }

    fn insufficient_status(id: u32) -> Status {
        Status::Done {
            cached: false,
            answer: Answer::Insufficient {
                id,
                status: Abstention::Insufficient,
            },
        }
    }

    fn assert_unattributed_contract(
        rec_val: &Value,
        page_val: &Value,
        bucket_id: &str,
        expected_reason: &str,
    ) {
        let ov = &rec_val["bucketOverview"][bucket_id];
        assert_eq!(ov["attributionStatus"], "unattributed");
        assert_eq!(ov["attributionReason"], expected_reason);
        assert!(ov.get("shareSumBytes").is_none());
        assert!(ov.get("residualBytes").is_none());
        assert_eq!(ov["protectedBytes"], 0);
        if let Some(dots) = ov.get("dots").and_then(|v| v.as_array()) {
            assert!(dots.iter().all(|d| d["shareBytes"] == 0));
        }

        assert_eq!(page_val["attributionStatus"], "unattributed");
        assert_eq!(page_val["attributionReason"], expected_reason);
        assert!(page_val.get("shareSumBytes").is_none());
        assert!(page_val.get("residualBytes").is_none());
        for row in page_val["items"].as_array().unwrap() {
            assert!(
                row.get("shareBytes").is_none(),
                "unattributed SuggestionView must omit shareBytes: {row}"
            );
            assert_eq!(row["attributionStatus"], "unattributed");
            assert_eq!(row["attributionReason"], expected_reason);
        }
    }

    #[test]
    fn share_bytes_deducts_nearest_card_descendants_respects_path_components_and_bounds_by_bucket_total() {
        let f = Fixture::new(6);
        let mut job = f.launch(Mode::New, super::super::tests::complete());
        job.until(Phase::Published);
        let mut v =
            published::load(&f.config, f.manager.active_snapshot().unwrap(), &job.id).unwrap();

        // Construct a realistic same-bucket tree:
        // [0] root\Cache (100 B) — parent (note: child [1] is Insufficient so levels() escalates [0] to Protected)
        // [1] root\Cache\Mid (60 B) — ABSTAINED (Insufficient -> no card!)
        // [2] root\Cache\Mid\Leaf (40 B) — grandchild whose nearest card ancestor is [0]
        // [3] root\Cache\Sub (25 B) — direct child of [0]
        // [4] root\Cache2 (30 B) — prefix-similar sibling, NOT a child of root\Cache!
        // [5] root\Cache2\Inner (10 B) — direct child of [4] (Cache2 own share = 30 - 10 = 20)
        let p_cache = f.root.join("Cache");
        let p_mid = p_cache.join("Mid");
        let p_leaf = p_mid.join("Leaf");
        let p_sub = p_cache.join("Sub");
        let p_cache2 = f.root.join("Cache2");
        let p_cache2_inner = p_cache2.join("Inner");
        let specs = [
            (p_cache, 100u64, Some(Level::Suggested)),
            (p_mid, 60u64, None),
            (p_leaf, 40u64, Some(Level::Review)),
            (p_sub, 25u64, Some(Level::Suggested)),
            (p_cache2, 30u64, Some(Level::Suggested)),
            (p_cache2_inner, 10u64, Some(Level::Review)),
        ];
        let bucket = v.p.items[0].bucket;
        for (i, (path, size, verdict)) in specs.into_iter().enumerate() {
            v.d.rows[i].path = path.clone();
            v.p.items[i].entry.path = path;
            v.p.items[i].entry.size = size;
            v.p.items[i].entry.advice = Advice::Suggested;
            v.p.items[i].bucket = bucket;
            v.d.rows[i].status = match verdict {
                Some(advice) => decision_status(i as u32 + 1, advice),
                None => insufficient_status(i as u32 + 1),
            };
        }

        // Raw bytes sum of the 5 card rows = 100 + 40 + 25 + 30 + 10 = 205 > 130 (true outermost total)!
        // Nearest-card-ancestor deduction:
        // - [0] Cache: 100 - (40 + 25) = 35 (skips abstained Mid, deducts Leaf & Sub, ignores Cache2!)
        // - [1] Mid: None (abstained)
        // - [2] Leaf: 40
        // - [3] Sub: 25
        // - [4] Cache2: 30 - 10 = 20 (deducts Inner, never treated as child of Cache)
        // - [5] Cache2\Inner: 10
        // Total deduplicated shares = 35 + 40 + 25 + 20 + 10 = 130 <= bucket_direct_total (6 * 11 MiB).
        let verdicts = published::levels(&v.d, &v.p);
        assert_eq!(
            verdicts,
            vec![
                Some(Level::Protected), // escalated because descendant Mid is Insufficient
                None,
                Some(Level::Review),
                Some(Level::Suggested),
                Some(Level::Suggested),
                Some(Level::Review),
            ]
        );
        let proj = published::project_attribution(&v.d, &v.p, &verdicts);
        assert_eq!(
            proj.item_shares,
            vec![Some(35), None, Some(40), Some(25), Some(20), Some(10)]
        );
        let b_attr = proj.buckets[bucket.index()];
        assert_eq!(b_attr.status, AttributionStatus::Trusted);
        assert_eq!(b_attr.reason, None);
        let bucket_total = v.p.snapshot.bucket_totals[bucket.index()];
        assert_eq!(b_attr.bucket_bytes, bucket_total);
        assert_eq!(b_attr.share_sum_bytes, Some(130));
        assert_eq!(b_attr.residual_bytes, Some(bucket_total - 130));
        assert_eq!(
            b_attr.share_sum_bytes.unwrap() + b_attr.residual_bytes.unwrap(),
            b_attr.bucket_bytes
        );

        // Receipt bucket_overview carries per-bucket counts, attributionStatus, W/R=T, protectedBytes, bounded dots, and zero names/paths.
        let rec = published::receipt(&v.d, &v.p, 1_798_340_390);
        let rec_json = serde_json::to_string(&rec).unwrap();
        assert!(
            !rec_json.contains("Cache")
                && !rec_json.contains("Leaf")
                && !rec_json.contains("MockCredential")
        );
        let rec_val = json!(rec);
        let ov = &rec_val["bucketOverview"][bucket.id()];
        assert_eq!(ov["suggested"], 2);
        assert_eq!(ov["review"], 2);
        assert_eq!(ov["protected"], 1);
        assert_eq!(ov["insufficient"], 1);
        assert_eq!(ov["protectedBytes"], 35);
        assert_eq!(ov["attributionStatus"], "trusted");
        assert!(ov.get("attributionReason").is_none());
        assert_eq!(ov["bucketBytes"], bucket_total);
        assert_eq!(ov["shareSumBytes"], 130);
        assert_eq!(ov["residualBytes"], bucket_total - 130);
        let dots = ov["dots"].as_array().unwrap();
        assert_eq!(dots.len(), 4);
        assert_eq!(dots[0]["verdict"], "review");
        assert_eq!(dots[0]["shareBytes"], 40);
        assert_eq!(dots[1]["verdict"], "suggested");
        assert_eq!(dots[1]["shareBytes"], 25);
        assert_eq!(dots[2]["verdict"], "suggested");
        assert_eq!(dots[2]["shareBytes"], 20);
        assert_eq!(dots[3]["verdict"], "review");
        assert_eq!(dots[3]["shareBytes"], 10);

        // Inconsistent child > parent (even when raw sum 100+40+90+30+10 = 270 << bucket_total!)
        // MUST degrade entire bucket to unattributed(invalid_share) with shareBytes omitted.
        v.p.items[3].entry.size = 90; // 40 + 90 = 130 > parent 100
        let bad_proj = published::project_attribution(&v.d, &v.p, &verdicts);
        assert_eq!(bad_proj.item_shares, vec![None, None, None, None, None, None]);
        assert_eq!(
            bad_proj.buckets[bucket.index()].status,
            AttributionStatus::Unattributed
        );
        assert_eq!(
            bad_proj.buckets[bucket.index()].reason,
            Some(AttributionReason::InvalidShare)
        );
        assert_eq!(bad_proj.buckets[bucket.index()].share_sum_bytes, None);
        assert_eq!(bad_proj.buckets[bucket.index()].residual_bytes, None);
        let bad_rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
        let ctx = Context::new(&v.p.snapshot, &v.cfg.api_key).unwrap();
        let bad_page = json!(published::page_from_publication(
            &v,
            &ctx,
            &job.id,
            bucket.id(),
            None
        )
        .unwrap());
        assert_unattributed_contract(&bad_rec, &bad_page, bucket.id(), "invalid_share");
    }

    #[test]
    fn published_page_emits_share_bytes_and_bounds_overview_dots_to_five_per_bucket() {
        let f = Fixture::new(7);
        let mut job = f.launch(Mode::New, super::super::tests::complete());
        let pub_ev = job.until(Phase::Published);
        let receipt = pub_ev.payload.published.as_ref().unwrap();
        let page = f.page(&job.id).unwrap();
        let rows = page["items"].as_array().unwrap();
        assert_eq!(rows.len(), 7);
        for row in rows {
            assert_eq!(row["shareBytes"], row["bytes"]);
            assert_eq!(row["attributionStatus"], "trusted");
            assert!(row.get("attributionReason").is_none());
        }
        let rec_val = json!(receipt);
        let ov_map = rec_val["bucketOverview"].as_object().unwrap();
        assert!(!ov_map.is_empty());
        for (_, ov) in ov_map {
            assert_eq!(ov["attributionStatus"], "trusted");
            assert!(ov.get("attributionReason").is_none());
            assert_eq!(
                ov["shareSumBytes"].as_u64().unwrap() + ov["residualBytes"].as_u64().unwrap(),
                ov["bucketBytes"].as_u64().unwrap()
            );
            let dots = ov["dots"].as_array().unwrap();
            assert!(dots.len() <= 5, "per-bucket overview dots must stay <= 5");
            let total_dot_count: u64 = dots.iter().map(|d| d["count"].as_u64().unwrap()).sum();
            assert_eq!(total_dot_count, 7);
        }
    }

    #[test]
    fn attribution_handles_deep_nesting_missing_ancestor_fallback_same_name_diff_id_and_direct_file_residual() {
        let mut f = Fixture::new(6);
        // Add a top-level file so real bucket total T > sum(direct_dirs) and verify exact W + R == T.
        fs::File::create_new(f.root.join("loose.bin"))
            .unwrap()
            .set_len(5_000_000)
            .unwrap();
        f.rescan();
        let mut job = f.launch(Mode::New, super::super::tests::complete());
        job.until(Phase::Published);
        let mut v =
            published::load(&f.config, f.manager.active_snapshot().unwrap(), &job.id).unwrap();
        let bucket = v.p.items[0].bucket;
        let t = v.p.snapshot.bucket_totals[bucket.index()];
        assert!(t >= 6 * 11 * 1024 * 1024 + 5_000_000);

        // 1) 3-level deep nesting: Grand(200) -> Mid(120) -> Leaf(35) => shares 80, 85, 35 (sum = 200)
        // 2) Ancestor-not-a-card fallback: Outer(500, Insufficient) -> ChildA(110), ChildB(90) => shares 110, 90 (neither deducted from each other)
        // 3) Same displayName ("Logs") at different paths with different IDs:
        //    ChildA = root\Outer\Logs (name="Logs", id=3), ChildB = root\OtherBranch\Logs (name="Logs", id=4)
        //    => BOTH trusted, NO name-based ancestry guessing!
        let specs = [
            (f.root.join("Grand"), "Grand", 200u64, Some(Level::Suggested)),
            (f.root.join("Grand").join("Mid"), "Mid", 120u64, Some(Level::Review)),
            (
                f.root.join("Grand").join("Mid").join("Leaf"),
                "Leaf",
                35u64,
                Some(Level::Suggested),
            ),
            (f.root.join("Outer"), "Outer", 500u64, None),
            (
                f.root.join("Outer").join("Logs"),
                "Logs",
                110u64,
                Some(Level::Suggested),
            ),
            (
                f.root.join("OtherBranch").join("Logs"),
                "Logs",
                90u64,
                Some(Level::Review),
            ),
        ];
        for (i, (path, name, size, verdict)) in specs.into_iter().enumerate() {
            v.d.rows[i].object_id = format!("obj-{i}");
            v.d.rows[i].path = path.clone();
            v.p.items[i].entry.path = path;
            v.p.items[i].entry.name = name.into();
            v.p.items[i].entry.size = size;
            v.p.items[i].entry.advice = Advice::Suggested;
            v.p.items[i].bucket = bucket;
            v.d.rows[i].status = match verdict {
                Some(advice) => decision_status(i as u32 + 1, advice),
                None => insufficient_status(i as u32 + 1),
            };
        }

        let verdicts = published::levels(&v.d, &v.p);
        let proj = published::project_attribution(&v.d, &v.p, &verdicts);
        assert_eq!(
            proj.item_shares,
            vec![Some(80), Some(85), Some(35), None, Some(110), Some(90)]
        );
        let attr = proj.buckets[bucket.index()];
        assert_eq!(attr.status, AttributionStatus::Trusted);
        assert_eq!(attr.reason, None);
        assert_eq!(attr.share_sum_bytes, Some(400));
        assert_eq!(attr.residual_bytes, Some(t - 400));
        assert_eq!(
            attr.share_sum_bytes.unwrap() + attr.residual_bytes.unwrap(),
            attr.bucket_bytes
        );

        let ctx = Context::new(&v.p.snapshot, &v.cfg.api_key).unwrap();
        let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
        assert_eq!(page["attributionStatus"], "trusted");
        assert!(page.get("attributionReason").is_none());
        assert_eq!(page["bucketBytes"], t);
        assert_eq!(page["shareSumBytes"], 400);
        assert_eq!(page["residualBytes"], t - 400);
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 5);
        let mut positive_ids = std::collections::HashSet::new();
        let mut sum = 0u64;
        for row in items {
            assert_eq!(row["attributionStatus"], "trusted");
            assert!(row.get("attributionReason").is_none());
            let w = row["shareBytes"].as_u64().unwrap();
            if w > 0 {
                assert!(positive_ids.insert(row["objectId"].as_str().unwrap().to_string()));
            }
            sum += w;
        }
        assert_eq!(positive_ids.len(), 5);
        assert_eq!(sum, 400);
        assert_eq!(sum + page["residualBytes"].as_u64().unwrap(), t);
    }

    #[test]
    fn attribution_rejects_duplicate_id_same_path_conflict_overflow_zero_share_missing_share_and_no_cards() {
        let f = Fixture::new(3);
        let mut job = f.launch(Mode::New, super::super::tests::complete());
        job.until(Phase::Published);
        let base = published::load(&f.config, f.manager.active_snapshot().unwrap(), &job.id).unwrap();
        let bucket = base.p.items[0].bucket;
        let bucket_total = base.p.snapshot.bucket_totals[bucket.index()];
        let ctx = Context::new(&base.p.snapshot, &base.cfg.api_key).unwrap();

        let clone_pub = || published::Publication {
            p: Prepared {
                ticket: String::new(),
                issued: base.p.issued,
                snapshot: base.p.snapshot.clone(),
                policy: base.p.policy,
                config_digest: base.p.config_digest,
                items: base
                    .p
                    .items
                    .iter()
                    .map(|c| Candidate {
                        object_id: c.object_id,
                        parent_id: c.parent_id,
                        bucket: c.bucket,
                        entry: c.entry.clone(),
                        identity: c.identity,
                        modified: c.modified,
                        evidence_hash: c.evidence_hash,
                        card: c.card.clone(),
                        local_hint: c.local_hint,
                    })
                    .collect(),
            },
            d: base.d.clone(),
            cfg: base.cfg.clone(),
            latest: base.latest,
        };

        // 1) Duplicate object_id (even when raw sum << T) -> unattributed(invalid_share)
        {
            let mut v = clone_pub();
            for i in 0..3 {
                v.p.items[i].entry.size = 100;
            }
            v.d.rows[1].object_id = v.d.rows[0].object_id.clone();
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
            assert_unattributed_contract(&rec, &page, bucket.id(), "invalid_share");
        }

        // 2) Same path with different IDs (case-insensitive conflict on Windows, raw sum << T) -> unattributed(invalid_share)
        {
            let mut v = clone_pub();
            let conflict_a = f.root.join("SameDir");
            let conflict_b = f.root.join("samedir");
            v.d.rows[0].object_id = "id-a".into();
            v.d.rows[1].object_id = "id-b".into();
            v.d.rows[0].path = conflict_a.clone();
            v.p.items[0].entry.path = conflict_a;
            v.p.items[0].entry.size = 50;
            v.d.rows[1].path = conflict_b.clone();
            v.p.items[1].entry.path = conflict_b;
            v.p.items[1].entry.size = 60;
            v.p.items[2].entry.size = 70;
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
            assert_unattributed_contract(&rec, &page, bucket.id(), "invalid_share");
        }

        // 3) W > T (overflow) -> unattributed(overflow)
        {
            let mut v = clone_pub();
            v.p.items[0].entry.size = bucket_total + 1;
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
            assert_unattributed_contract(&rec, &page, bucket.id(), "overflow");
        }

        // 4) All-zero shares (cards exist, every share == 0) -> unattributed(zero_share)
        {
            let mut v = clone_pub();
            for i in 0..3 {
                v.p.items[i].entry.size = 0;
            }
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
            assert_unattributed_contract(&rec, &page, bucket.id(), "zero_share");
        }

        // 5) Missing share (empty object_id or structural row/item length mismatch) -> unattributed(missing_share)
        {
            let mut v = clone_pub();
            v.d.rows[0].object_id.clear();
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
            assert_unattributed_contract(&rec, &page, bucket.id(), "missing_share");

            let verdicts = published::levels(&v.d, &v.p);
            let truncated = published::project_attribution(&v.d, &v.p, &verdicts[..1]);
            assert_eq!(truncated.buckets[bucket.index()].status, AttributionStatus::Unattributed);
            assert_eq!(truncated.buckets[bucket.index()].reason, Some(AttributionReason::MissingShare));
            assert!(truncated.item_shares.iter().all(Option::is_none));
        }

        // 6) No cards in bucket (all rows Insufficient -> 0 cards, AND non-candidate empty bucket with T > 0) -> unattributed(no_cards)
        {
            let mut v = clone_pub();
            for i in 0..3 {
                v.d.rows[i].status = insufficient_status(i as u32 + 1);
            }
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
            assert_eq!(page["items"], json!([]));
            assert_unattributed_contract(&rec, &page, bucket.id(), "no_cards");

            // Query a completely empty bucket ("cache") that has 0 cards:
            let empty_page = json!(published::page_from_publication(&v, &ctx, &job.id, "cache", None).unwrap());
            assert_eq!(empty_page["items"], json!([]));
            assert_eq!(empty_page["attributionStatus"], "unattributed");
            assert_eq!(empty_page["attributionReason"], "no_cards");
            assert!(empty_page.get("shareSumBytes").is_none());
            assert!(empty_page.get("residualBytes").is_none());
        }

        // 7) Partial zero-share mixed with positive share (parent=100, child=100 -> parent share=0, child share=100) stays trusted with W+R=T
        {
            let mut v = clone_pub();
            let p_parent = f.root.join("FullChildParent");
            let p_child = p_parent.join("OnlyChild");
            v.d.rows[0].path = p_parent.clone();
            v.p.items[0].entry.path = p_parent;
            v.p.items[0].entry.size = 100;
            v.d.rows[1].path = p_child.clone();
            v.p.items[1].entry.path = p_child;
            v.p.items[1].entry.size = 100;
            v.d.rows[2].status = insufficient_status(3);
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let page = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
            assert_eq!(rec["bucketOverview"][bucket.id()]["attributionStatus"], "trusted");
            assert_eq!(page["attributionStatus"], "trusted");
            assert_eq!(page["shareSumBytes"], 100);
            assert_eq!(page["residualBytes"], bucket_total - 100);
            assert_eq!(page["items"][0]["shareBytes"], 0);
            assert_eq!(page["items"][1]["shareBytes"], 100);
            let positive_ids: Vec<_> = page["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["shareBytes"].as_u64().unwrap() > 0)
                .map(|r| r["objectId"].as_str().unwrap())
                .collect();
            assert_eq!(positive_ids.len(), 1);
            assert_eq!(positive_ids[0], v.d.rows[1].object_id);
        }

        // 8) Cross-bucket duplicate object_id degrades BOTH buckets to unattributed(invalid_share)
        {
            let mut v = clone_pub();
            v.p.items[0].bucket = Bucket::Cache;
            v.p.items[0].entry.size = 50;
            v.p.items[1].bucket = Bucket::Other;
            v.p.items[1].entry.size = 50;
            v.d.rows[1].object_id = v.d.rows[0].object_id.clone();
            v.p.items[2].bucket = Bucket::Other;
            v.p.items[2].entry.size = 50;
            let rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
            let p_cache = json!(published::page_from_publication(&v, &ctx, &job.id, "cache", None).unwrap());
            let p_other = json!(published::page_from_publication(&v, &ctx, &job.id, "other", None).unwrap());
            assert_unattributed_contract(&rec, &p_cache, "cache", "invalid_share");
            assert_unattributed_contract(&rec, &p_other, "other", "invalid_share");
        }
    }

    #[test]
    fn empty_non_zero_bucket_with_zero_candidates_emits_no_cards_in_bucket_overview() {
        let mut f = Fixture::new(2);
        // Create a real top-level cache dir named "Temp" (known identity -> skipped by policy, but contributes to cache bucket total T > 0)
        let temp_dir = f.root.join("Temp");
        fs::create_dir_all(&temp_dir).unwrap();
        fs::File::create_new(temp_dir.join("junk.tmp"))
            .unwrap()
            .set_len(2 * 1024 * 1024)
            .unwrap();
        f.rescan();
        let mut job = f.launch(Mode::New, super::super::tests::complete());
        let pub_ev = job.until(Phase::Published);
        let rec = json!(pub_ev.payload.published.as_ref().unwrap());
        let cache_ov = &rec["bucketOverview"]["cache"];
        assert_eq!(cache_ov["attributionStatus"], "unattributed");
        assert_eq!(cache_ov["attributionReason"], "no_cards");
        assert!(cache_ov["bucketBytes"].as_u64().unwrap() >= 2 * 1024 * 1024);
        assert!(cache_ov.get("shareSumBytes").is_none());
        assert!(cache_ov.get("residualBytes").is_none());
        let snap = f.manager.active_snapshot().unwrap();
        let cache_page = json!(published::items(&f.config, snap, &job.id, Some("cache".into()), None).unwrap());
        assert_eq!(cache_page["items"], json!([]));
        assert_eq!(cache_page["attributionStatus"], "unattributed");
        assert_eq!(cache_page["attributionReason"], "no_cards");
        assert_eq!(cache_page["bucketBytes"], cache_ov["bucketBytes"]);
    }

    #[test]
    fn attribution_is_consistent_across_40_item_page_boundary_for_trusted_and_unattributed() {
        let f = Fixture::new(45);
        let mut job = f.launch(Mode::New, super::super::tests::complete());
        job.until(Phase::Published);

        // A) End-to-end real published::items across 40-item page boundary (45 items -> 40 + 5)
        let snap = f.manager.active_snapshot().unwrap();
        let p1 = json!(published::items(&f.config, snap.clone(), &job.id, Some("other".into()), None).unwrap());
        let cursor = p1["nextCursor"].as_str().unwrap().to_string();
        let p2 = json!(published::items(&f.config, snap.clone(), &job.id, Some("other".into()), Some(cursor)).unwrap());
        assert_eq!(p1["items"].as_array().unwrap().len(), 40);
        assert_eq!(p2["items"].as_array().unwrap().len(), 5);
        assert!(p2["nextCursor"].is_null());
        assert_eq!(p1["attributionStatus"], "trusted");
        assert_eq!(p2["attributionStatus"], "trusted");
        assert_eq!(p1["bucketBytes"], p2["bucketBytes"]);
        assert_eq!(p1["shareSumBytes"], p2["shareSumBytes"]);
        assert_eq!(p1["residualBytes"], p2["residualBytes"]);
        assert_eq!(
            p1["shareSumBytes"].as_u64().unwrap() + p1["residualBytes"].as_u64().unwrap(),
            p1["bucketBytes"].as_u64().unwrap()
        );

        // B) Parent on Page 1 (index 0) and child on Page 2 (index 42):
        //    First trusted (parent 100, child 40 -> shares 60 & 40 across pages),
        //    then invalid on Page 2 (child 120 > parent 100 -> BOTH page 1 and page 2 become unattributed, later page cannot resurrect!).
        let mut v = published::load(&f.config, snap.clone(), &job.id).unwrap();
        let bucket = v.p.items[0].bucket;
        let t = v.p.snapshot.bucket_totals[bucket.index()];
        for i in 0..45 {
            let p = f.root.join(format!("item_{i:03}"));
            v.d.rows[i].path = p.clone();
            v.p.items[i].entry.path = p;
            v.p.items[i].entry.size = 100;
            v.p.items[i].bucket = bucket;
        }
        let child_path = v.p.items[0].entry.path.join("DeepChild");
        v.d.rows[42].path = child_path.clone();
        v.p.items[42].entry.path = child_path;
        v.p.items[42].entry.size = 40;

        let ctx = Context::new(&v.p.snapshot, &v.cfg.api_key).unwrap();
        let tp1 = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
        let tcursor = tp1["nextCursor"].as_str().unwrap().to_string();
        let tp2 = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), Some(tcursor)).unwrap());
        let expected_w = 43 * 100 + 60 + 40; // parent(60) + child(40) + 43 independent(100)
        assert_eq!(tp1["attributionStatus"], "trusted");
        assert_eq!(tp2["attributionStatus"], "trusted");
        assert_eq!(tp1["shareSumBytes"], expected_w);
        assert_eq!(tp2["shareSumBytes"], expected_w);
        assert_eq!(tp1["residualBytes"], t - expected_w);
        assert_eq!(tp2["residualBytes"], t - expected_w);
        assert_eq!(tp1["items"][0]["shareBytes"], 60);
        assert_eq!(tp2["items"][2]["shareBytes"], 40);
        let page_share_sum: u64 = tp1["items"]
            .as_array()
            .unwrap()
            .iter()
            .chain(tp2["items"].as_array().unwrap().iter())
            .map(|r| r["shareBytes"].as_u64().unwrap())
            .sum();
        assert_eq!(page_share_sum, expected_w);
        assert_eq!(page_share_sum + tp1["residualBytes"].as_u64().unwrap(), t);

        // Now corrupt child on Page 2 (child 120 > parent 100; raw sum still << T):
        // BOTH Page 1 and Page 2 and Receipt MUST report unattributed(invalid_share) with shareBytes omitted!
        v.p.items[42].entry.size = 120;
        let bad_rec = json!(published::receipt(&v.d, &v.p, 1_798_340_390));
        let bp1 = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), None).unwrap());
        let bcursor = bp1["nextCursor"].as_str().unwrap().to_string();
        let bp2 = json!(published::page_from_publication(&v, &ctx, &job.id, bucket.id(), Some(bcursor)).unwrap());
        assert_unattributed_contract(&bad_rec, &bp1, bucket.id(), "invalid_share");
        assert_unattributed_contract(&bad_rec, &bp2, bucket.id(), "invalid_share");
        assert_eq!(bp1["items"].as_array().unwrap().len(), 40);
        assert_eq!(bp2["items"].as_array().unwrap().len(), 5);
    }
}
