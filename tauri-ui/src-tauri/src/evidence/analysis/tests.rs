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
    use super::super::wire::{Abstention, Level};
    use super::*;
    use dashao_huo::model::Advice;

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
            match verdict {
                Some(advice) => {
                    v.d.rows[i].status = Status::Done {
                        cached: false,
                        answer: Answer::Decision {
                            id: i as u32 + 1,
                            purpose: "测试用途".into(),
                            advice,
                            reason: "测试依据".into(),
                            impact: "测试影响".into(),
                            evidence_refs: vec!["name".into()],
                            kind: None,
                        },
                    };
                }
                None => {
                    v.d.rows[i].status = Status::Done {
                        cached: false,
                        answer: Answer::Insufficient {
                            id: i as u32 + 1,
                            status: Abstention::Insufficient,
                        },
                    };
                }
            }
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
        let shares = published::share_bytes(&v.d, &v.p, &verdicts);
        assert_eq!(
            shares,
            vec![Some(35), None, Some(40), Some(25), Some(20), Some(10)]
        );
        let sum_shares: u64 = shares.iter().flatten().sum();
        let bucket_total: u64 = v
            .p
            .snapshot
            .direct
            .values()
            .filter(|e| bucket_from_entry(e) == bucket)
            .map(|e| e.size)
            .sum();
        assert_eq!(sum_shares, 130);
        assert!(sum_shares <= bucket_total);

        // Receipt bucket_overview carries per-bucket counts, protectedBytes, bounded dots, and zero names/paths.
        let rec = published::receipt(&v.d, &v.p, 1_798_340_390);
        let rec_json = serde_json::to_string(&rec).unwrap();
        assert!(
            !rec_json.contains("Cache")
                && !rec_json.contains("Leaf")
                && !rec_json.contains("MockCredential")
        );
        let ov = &json!(rec)["bucketOverview"][bucket.id()];
        assert_eq!(ov["suggested"], 2);
        assert_eq!(ov["review"], 2);
        assert_eq!(ov["protected"], 1);
        assert_eq!(ov["insufficient"], 1);
        assert_eq!(ov["protectedBytes"], 35);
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

        // Inconsistent child > parent triggers safe None fallback for that bucket.
        v.p.items[3].entry.size = 90; // 40 + 90 = 130 > parent 100
        let bad_shares = published::share_bytes(&v.d, &v.p, &verdicts);
        assert_eq!(bad_shares, vec![None, None, None, None, None, None]);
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
        }
        let rec_val = json!(receipt);
        let ov_map = rec_val["bucketOverview"].as_object().unwrap();
        assert!(!ov_map.is_empty());
        for (_, ov) in ov_map {
            let dots = ov["dots"].as_array().unwrap();
            assert!(dots.len() <= 5, "per-bucket overview dots must stay <= 5");
            let total_dot_count: u64 = dots.iter().map(|d| d["count"].as_u64().unwrap()).sum();
            assert_eq!(total_dot_count, 7);
        }
    }
}
