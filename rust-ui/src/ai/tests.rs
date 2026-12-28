use super::*;
use crate::{
    ai_config::Protocol,
    model::{Advice, Kind},
};
use std::{fs, path::Path, time::SystemTime};

fn target(root: &Path, name: &str) -> Entry {
    let path = root.join(name);
    fs::create_dir(&path).unwrap();
    Entry {
        path,
        name: name.to_owned(),
        is_dir: true,
        size: 100,
        complete: true,
        modified: None,
        kind: Kind::Other,
        advice: Advice::Review,
    }
}

#[test]
fn duplicate_ids_invalid_text_and_actions_are_discarded() {
    let rows = json!({"items":[{"id":1,"purpose":"操作日志"},{"id":"2","purpose":"模组"},
        {"id":1,"purpose":"编译输出"},{"id":4,"purpose":"请立即删除"},{"id":5,"purpose":"https://example.test"},
        {"id":6,"purpose":"资源文件"}, {"id":7,"purpose":"abc\u{202e}xyz"}]});
    let privacy = Privacy::new("");
    assert_eq!(
        parse(&format!("```json\n{rows}\n```"), &privacy),
        HashMap::from([(
            6,
            Decision {
                purpose: "资源文件".into(),
                ..Default::default()
            }
        )])
    );
    assert!(parse("not json", &privacy).is_empty());
}

#[test]
fn advice_requires_safe_evidence_and_cannot_authorize_cleanup() {
    let rows = json!({"items":[
        {"id":1,"purpose":"资源缓存","kind":"games","advice":"clean","reason":"缓存副本","risk":"重新下载"},
        {"id":2,"purpose":"资源缓存","kind":"fake","advice":"suggested","reason":"请删除文件","risk":"重新下载"},
        {"id":3,"purpose":"资源缓存","kind":"dev","advice":"suggested","reason":"缓存副本","risk":"samplekey"},
        {"id":4,"purpose":"资源缓存","advice":"suggested","reason":"缓存副本"},
        {"id":5,"purpose":"资源缓存","advice":"review","risk":"缓存丢失"}
    ]});
    let answers = parse(&rows.to_string(), &Privacy::new("samplekey"));
    assert_eq!(answers[&1].kind, Some(Kind::Games));
    // Parsing accepts a `clean` classification only with basis + impact;
    // accepting the tier here is not authorization. The page clamps it
    // against local hard protections and preflight re-checks locally.
    assert_eq!(answers[&1].advice, Some(Advice::Clean));
    assert!(answers[&1].is_complete());
    for id in 2..=4 {
        assert_eq!(answers[&id].advice, None);
    }
    assert_eq!(answers[&2].kind, None);
    assert!(answers[&2].reason.is_empty());
    assert!(answers[&3].risk.is_empty());
    assert_eq!(answers[&5].advice, Some(Advice::Review));
}

#[test]
fn impact_field_and_completeness_gate_purpose_only_replies() {
    let rows = json!({"items":[
        {"id":1,"purpose":"渲染缓存","advice":"clean","reason":"可重新生成的缓存","impact":"之后需要重新下载"},
        {"id":2,"purpose":"资源缓存","advice":"suggested","reason":"缓存副本"},
        {"id":3,"purpose":"开发资料"},
        {"id":4,"purpose":"项目源码","advice":"protected","reason":"包含未发布的工程文件","impact":"会丢失源码"}
    ]});
    let answers = parse(&rows.to_string(), &Privacy::new(""));
    assert_eq!(answers[&1].advice, Some(Advice::Clean));
    assert_eq!(answers[&1].impact_text(), "之后需要重新下载");
    assert!(answers[&1].is_complete());
    // Suggested without basis+impact is not a usable classification.
    assert_eq!(answers[&2].advice, None);
    assert!(!answers[&2].is_complete());
    // Purpose-only is a label, never a complete analysis result.
    assert_eq!(answers[&3].advice, None);
    assert!(!answers[&3].is_complete());
    assert_eq!(answers[&4].advice, Some(Advice::Protected));
    assert!(answers[&4].is_complete());
}

#[test]
fn partial_reply_retries_only_missing_and_never_exports_paths_or_files() {
    let root = std::env::temp_dir().join(format!("purpose-retry-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items = [
        target(&root, "工具"),
        target(&root, "资源"),
        target(&root, ".ssh"),
    ];
    let first = &items[0].path;
    let cache = root.join("cache.json");
    let files = [
        "private_name.pdf",
        "plugin.dll",
        "app.exe",
        "UnityPlayer.dll",
        "settings.sensitive",
        "Cargo.toml",
    ];
    for file in files {
        fs::write(first.join(file), b"fixture content").unwrap();
    }
    let sub = first.join("alice@example.test");
    fs::create_dir(&sub).unwrap();
    let keep = KeepList::default();
    let config = Config::default();
    let stop = AtomicBool::new(false);
    let mut events = vec![];
    identify(
        &config,
        &items,
        &keep,
        &stop,
        |ev| events.push(ev),
        Some(cache.clone()),
        |batch| {
            let text = prompt(batch);
            assert_eq!(batch.len(), 2);
            for secret in [
                "purpose-retry",
                "private_name",
                "unityplayer",
                "dll",
                "exe",
                "sensitive",
                "fixture content",
                "alice",
                ".ssh",
            ] {
                assert!(!text.contains(secret));
            }
            assert!(text.contains("pdf") && text.contains("cargo.toml"));
            assert!(text.contains("\"game\"") && text.contains("\"app\""));
            Ok(Reply { issue:None,
                text: r#"{"items":[{"id":1,"purpose":"开发资料","kind":"dev","advice":"suggested","reason":"包含构建产物","risk":"需要重新编译"},{"id":3,"purpose":"项目"}]}"#
                    .into(),
                input: 42,
                output: 11,
            })
        },
    );
    assert!(matches!(
        events.as_slice(),
        [
            Event::Progress { done: 0, total: 2 },
            Event::Usage {
                input: 42,
                output: 11
            },
            Event::Identified { cached: false, .. },
            Event::Failed { count: 1, .. },
            Event::Progress { done: 2, total: 2 }
        ]
    ));
    let text = fs::read_to_string(&cache).unwrap();
    assert!(!text.contains("工具") && !text.contains("purpose-retry"));
    events.clear();
    identify(
        &config,
        &items,
        &keep,
        &stop,
        |ev| events.push(ev),
        Some(cache.clone()),
        |batch| {
            assert_eq!(batch.len(), 1);
            assert_eq!(batch[0].item.path, items[1].path);
            Ok(Reply {
                issue: None,
                text: r#"{"items":[{"id":2,"purpose":"音频素材"}]}"#.into(),
                input: 21,
                output: 7,
            })
        },
    );
    let Event::Identified {
        path,
        decision,
        cached: true,
        ..
    } = &events[1]
    else {
        panic!("expected cached decision");
    };
    assert_eq!(path, first);
    assert_eq!(decision.kind, Some(Kind::Dev));
    assert_eq!(decision.advice, Some(Advice::Suggested));
    assert_eq!(decision.reason, "包含构建产物");
    assert_eq!(decision.risk, "需要重新编译");
    assert!(matches!(&events[4],Event::Identified{path,cached:false,..} if path==&items[1].path));
    identify(
        &config,
        &items,
        &keep,
        &stop,
        |_| (),
        Some(cache.clone()),
        |_| panic!("all cached"),
    );
    fs::remove_file(cache).unwrap();
    for file in files {
        fs::remove_file(first.join(file)).unwrap();
    }
    fs::remove_dir(sub).unwrap();
    for item in items {
        fs::remove_dir(item.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn cancelling_in_flight_counts_usage_but_never_publishes_late_results() {
    let root = std::env::temp_dir().join(format!("purpose-stop-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items: Vec<_> = (0..=BATCH)
        .map(|i| target(&root, &format!("示例{i}")))
        .collect();
    let stop = AtomicBool::new(false);
    let mut events = vec![];
    identify(
        &Config::default(),
        &items,
        &KeepList::default(),
        &stop,
        |ev| events.push(ev),
        None,
        |batch| {
            assert_eq!(batch.len(), BATCH);
            stop.store(true, Ordering::Relaxed);
            Ok(Reply {
                issue: None,
                text: r#"[{"id":1,"purpose":"开发资料"}]"#.into(),
                input: 77,
                output: 11,
            })
        },
    );
    assert!(matches!(
        events.as_slice(),
        [
            Event::Progress { done: 0, total: 13 },
            Event::Usage {
                input: 77,
                output: 11
            }
        ]
    ));
    for item in items {
        fs::remove_dir(item.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn cache_is_scoped_to_the_model_endpoint_protocol_and_evidence() {
    let root = std::env::temp_dir();
    let mut item = target(&root, &format!("purpose-cache-{}", std::process::id()));
    fs::remove_dir(&item.path).unwrap();
    let config = Config::default();
    let key =
        |cfg: &Config, entry: &Entry| cache::fingerprint(cfg, entry, &json!({"types":{"jpg":1}}));
    let initial = key(&config, &item);
    let mut other = config.clone();
    other.model.push('2');
    assert_ne!(initial, key(&other, &item));
    other = config.clone();
    other.endpoint.push_str("/v2");
    assert_ne!(initial, key(&other, &item));
    other = config.clone();
    other.protocol = if config.protocol == Protocol::Chat {
        Protocol::Gemini
    } else {
        Protocol::Chat
    };
    assert_ne!(initial, key(&other, &item));
    assert_ne!(
        initial,
        cache::fingerprint(&config, &item, &json!({"types":{"jpg":2}}))
    );
    item.modified = Some(SystemTime::now());
    assert_ne!(initial, key(&config, &item));
}

#[test]
fn parallel_jobs_resume_beyond_120_and_ignore_replies_for_other_batches() {
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;
    let root = std::env::temp_dir().join(format!("ai-waves-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items: Vec<_> = (1..=131)
        .map(|n| target(&root, &format!("示例{n}")))
        .collect();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let config = Config::default();
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let plan = job::Plan {
        config: &config,
        keep: &keep,
        stop: &stop,
        scope: Some(&scope),
    };
    let cache = root.join("decisions.json");
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let sent = AtomicUsize::new(0);
    let request = |batch: &[Pending<'_>]| {
        let live = active.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(live, Ordering::SeqCst);
        sent.fetch_add(batch.len(), Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(if batch[0].id == 1 { 30 } else { 5 }));
        let mut results: Vec<_> = batch
            .iter()
            .rev()
            .map(|p| json!({"id":p.id,"purpose":format!("目录{}",p.id),"kind":"dev"}))
            .collect();
        if batch[0].id > 1 {
            results.push(json!({"id":1,"purpose":"错误归属"}));
        }
        active.fetch_sub(1, Ordering::SeqCst);
        Ok(Reply {
            issue: None,
            text: Value::Array(results).to_string(),
            input: batch.len() as u64,
            output: 0,
        })
    };
    let mut first = 0;
    plan.execute(
        &items,
        |ev| match ev {
            Event::Identified { .. } => first += 1,
            Event::Progress { done: 48, .. } => stop.store(true, Ordering::Release),
            _ => (),
        },
        Some(cache.clone()),
        request,
    );
    assert_eq!(first, 48);
    assert!((2..=4).contains(&peak.load(Ordering::Relaxed)));
    stop.store(false, Ordering::Release);
    let mut resolved = HashMap::new();
    let mut hits = 0;
    plan.execute(
        &items,
        |ev| match ev {
            Event::Identified {
                path,
                decision,
                cached,
                ..
            } => {
                hits += usize::from(cached);
                assert!(resolved.insert(path, decision.purpose).is_none());
            }
            Event::Failed { reason, .. } => panic!("{reason}"),
            _ => (),
        },
        Some(cache.clone()),
        request,
    );
    assert_eq!(hits, 48);
    assert_eq!(sent.load(Ordering::Relaxed), 131);
    assert_eq!(resolved.len(), items.len());
    for (i, item) in items.iter().enumerate() {
        assert_eq!(resolved[&item.path], format!("目录{}", i + 1));
        fs::remove_dir(&item.path).unwrap();
    }
    fs::remove_file(cache).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn failed_wave_stops_dispatch_and_retains_successful_siblings_and_usage() {
    use std::sync::atomic::AtomicUsize;
    let root = std::env::temp_dir().join(format!("ai-failure-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items: Vec<_> = (1..=64)
        .map(|n| target(&root, &format!("示例{n}")))
        .collect();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let calls = AtomicUsize::new(0);
    let mut counts = (0, 0, 0, 0);
    let plan = job::Plan {
        config: &Config::default(),
        keep: &KeepList::default(),
        stop: &AtomicBool::new(false),
        scope: Some(&scope),
    };
    plan.execute(
        &items,
        |ev| match ev {
            Event::Identified { .. } => counts.0 += 1,
            Event::Failed { count, .. } => counts.1 += count,
            Event::NotStarted { count, .. } => counts.3 += count,
            Event::Usage { input, output } => counts.2 += input + output,
            _ => (),
        },
        None,
        |batch| {
            calls.fetch_add(1, Ordering::SeqCst);
            if batch[0].id == 1 {
                return Err("failure".into());
            }
            let rows: Vec<_> = batch
                .iter()
                .map(|item| json!({"id":item.id,"purpose":"项目文件"}))
                .collect();
            Ok(Reply {
                issue: None,
                text: Value::Array(rows).to_string(),
                input: 4,
                output: 8,
            })
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(counts, (36, 12, 36, 16));
    for item in items {
        fs::remove_dir(item.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn one_extra_round_only_for_uncertain_large_folders_with_new_evidence() {
    use crate::index::{Index, Total};
    use std::sync::atomic::AtomicUsize;
    let root = std::env::temp_dir().join(format!("extra-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut index = Index::new(&root);
    let mut items = Vec::new();
    for (n, name) in ["资料库", "小文件", "大项目", "没有额外线索"]
        .into_iter()
        .enumerate()
    {
        let mut row = target(&root, name);
        row.size = if n == 1 { 12 << 20 } else { 900 << 20 };
        let id = index.insert(0, name.into()).unwrap();
        index.set(
            id,
            Total {
                bytes: row.size,
                ..Default::default()
            },
        );
        if n != 3 {
            fs::create_dir(row.path.join("作品")).unwrap();
            let child = index.insert(id, "作品".into()).unwrap();
            let mut total = Total {
                bytes: row.size,
                ..Default::default()
            };
            total.facts.observe("sample.jpg".as_ref(), false, None);
            index.set(child, total);
        }
        items.push(row);
    }
    let scope = Scope {
        root: root.clone(),
        index: Some(Arc::new(index)),
        excluded: Vec::new(),
    };
    let plan = job::Plan {
        config: &Config::default(),
        keep: &KeepList::default(),
        stop: &AtomicBool::new(false),
        scope: Some(&scope),
    };
    let calls = AtomicUsize::new(0);
    let mut refined = 0;
    let mut decisions = HashMap::new();
    let mut tokens = 0;
    let cache = root.join("result.json");
    plan.execute(&items, |event| match event {
        Event::Identified{path,decision,..}=>{decisions.insert(path,decision);}
        Event::Usage{input,output}=>tokens+=input+output,
        Event::Refining{total}=>refined+=total,
        Event::Failed{reason,..}=>panic!("{reason}"),
        _=>(),
    },Some(cache.clone()), |batch| {
        let text=if calls.fetch_add(1,Ordering::SeqCst)==0 {
            assert_eq!(batch.len(),4);
            json!([{"id":2,"purpose":"资料集"},{"id":3,"purpose":"图像库","kind":"media"},{"id":4,"purpose":"旧资料"}])
        } else {
            assert_eq!(batch.len(),1);
            assert_eq!(batch[0].item.path,items[0].path);
            assert!(batch[0].card["branches"].is_array());
            json!([{"id":1,"purpose":"摄影作品","kind":"media"}])
        };
        Ok(Reply{ issue:None,text:text.to_string(),input:40,output:10})
    });
    assert_eq!(
        (
            calls.load(Ordering::SeqCst),
            refined,
            decisions.len(),
            tokens
        ),
        (2, 1, 4, 100)
    );
    assert_eq!(decisions[&items[0].path].kind, Some(Kind::Media));
    plan.execute(
        &items,
        |_| (),
        Some(cache.clone()),
        |_| panic!("refined answers must be reused"),
    );
    // A fresh read simulates a restart. It must also verify the second-pass
    // fingerprint, even when a whole-drive job is now viewed as a single page.
    let mut page_scope = Scope {
        root: root.clone(),
        index: scope.index.clone(),
        excluded: Vec::new(),
    };
    let restore = |config: &Config, rows: &[Entry], view: &Scope| {
        restore_from(
            config,
            rows,
            plan.keep,
            plan.stop,
            view,
            Some(cache.clone()),
        )
    };
    let before = fs::read(&cache).unwrap();
    assert_eq!(restore(plan.config, &items, &page_scope), decisions);
    let mut other = plan.config.clone();
    other.model.push_str("-other");
    assert!(restore(&other, &items, &page_scope).is_empty());
    let mut changed = items.clone();
    changed[0].size += 1;
    changed[1].advice = Advice::Protected;
    page_scope.excluded.push(items[2].path.clone());
    let retained = restore(plan.config, &changed, &page_scope);
    // Protected rows still display valid cached AI purpose; stale/evicted rows do not.
    assert_eq!(retained.len(), 2);
    assert_eq!(retained[&items[3].path], decisions[&items[3].path]);
    assert_eq!(retained[&items[1].path], decisions[&items[1].path]);
    page_scope.excluded.clear();
    assert!(
        restore_from(
            plan.config,
            &items,
            plan.keep,
            &AtomicBool::new(true),
            &page_scope,
            Some(cache.clone())
        )
        .is_empty()
    );
    assert_eq!(fs::read(&cache).unwrap(), before);
    let mut failed = 0;
    plan.execute_with_policy(
        &items[..1],
        |event| {
            if let Event::Failed { count, .. } = event {
                failed += count;
            }
        },
        Some(cache.clone()),
        Reuse::ForceRefresh,
        |_| Err("offline".into()),
    );
    assert_eq!(failed, 1);
    assert_eq!(restore(plan.config, &items, &page_scope), decisions);
    plan.execute_with_policy(
        &items[..1],
        |event| {
            assert!(!matches!(event, Event::Identified { cached: true, .. }));
        },
        Some(cache.clone()),
        Reuse::ForceRefresh,
        |_| {
            Ok(Reply {
                issue: None,
                text: json!([{"id":1,"purpose":"摄影作品归档","kind":"media"}]).to_string(),
                input: 12,
                output: 4,
            })
        },
    );
    let fresh = restore(plan.config, &items, &page_scope);
    assert_eq!(fresh[&items[0].path].purpose, "摄影作品归档");
    assert_eq!(fresh.len(), 4);
    fs::remove_file(cache).unwrap();
    for (i, row) in items.iter().enumerate() {
        if i != 3 {
            fs::remove_dir(row.path.join("作品")).unwrap();
        }
        fs::remove_dir(&row.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn isolated_empty_response_keeps_other_batches_and_billed_usage() {
    let root = std::env::temp_dir().join(format!("ai-empty-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items: Vec<_> = (1..=64)
        .map(|n| target(&root, &format!("示例{n}")))
        .collect();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let plan = job::Plan {
        config: &Config::default(),
        keep: &KeepList::default(),
        stop: &AtomicBool::new(false),
        scope: Some(&scope),
    };
    for (all_empty, expected) in [(false, (52, 12, 0, 60)), (true, (0, 64, 0, 60))] {
        let mut counts = (0, 0, 0, 0);
        plan.execute(
            &items,
            |e| match e {
                Event::Identified { .. } => counts.0 += 1,
                Event::Failed { count, .. } => counts.1 += count,
                Event::NotStarted { count, .. } => counts.2 += count,
                Event::Usage { input, output } => counts.3 += input + output,
                _ => (),
            },
            None,
            |batch| {
                let empty = all_empty || batch[0].id == 1;
                let rows: Vec<_> = batch
                    .iter()
                    .map(|item| json!({"id":item.id,"purpose":"项目文件"}))
                    .collect();
                Ok(Reply {
                    issue: empty.then_some("empty"),
                    text: if empty {
                        String::new()
                    } else {
                        Value::Array(rows).to_string()
                    },
                    input: 6,
                    output: 4,
                })
            },
        );
        assert_eq!(counts, expected);
    }
    for item in items {
        fs::remove_dir(item.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn ambiguous_third_level_restores_its_independent_child_and_rechecks_changed_evidence() {
    use crate::index::{Index, Total};
    use std::sync::atomic::AtomicUsize;
    let root = std::env::temp_dir().join(format!("nested-ai-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut index = Index::new(&root);
    let mut parent = 0;
    let mut path = root.clone();
    let mut dirs = Vec::new();
    let mut item = target(&root, "Ollama");
    for name in ["Ollama", "LocalStore", "Models", "Artifacts", "Layer"] {
        if parent != 0 {
            item = target(&path, name);
        }
        path = item.path.clone();
        dirs.push(path.clone());
        parent = index.insert(parent, name.into()).unwrap();
        let mut total = Total {
            bytes: 80 << 20,
            ..Default::default()
        };
        if name == "Layer" {
            total.facts.observe("personal.gguf".as_ref(), false, None);
        }
        index.set(parent, total);
    }
    let mut scope = Scope {
        root: root.clone(),
        index: Some(Arc::new(index)),
        excluded: vec![],
    };
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let config = Config::default();
    let targets = evidence::candidates(&scope, &keep, &stop);
    assert_eq!(targets.len(), 3);
    let models = targets.iter().find(|e| e.name == "Models").unwrap();
    let cache = root.join("cache.json");
    let run = |scope: &Scope, allow_requests: bool| {
        let plan = job::Plan {
            config: &config,
            keep: &keep,
            stop: &stop,
            scope: Some(scope),
        };
        let calls = AtomicUsize::new(0);
        let mut found = HashMap::new();
        plan.execute(std::slice::from_ref(models),|ev|match ev {
            Event::Identified{path,decision,..}=>{found.insert(path,decision.purpose);},
            Event::Failed{reason,..}=>panic!("{reason}"),
            _=>(),
        },Some(cache.clone()),|rows|{
            assert!(allow_requests, "unchanged deep evidence must hit the cache");
            let text=prompt(rows);
            assert!(!text.contains("personal") && !text.contains("LocalStore") && !text.contains("nested-ai"));
            assert_eq!(rows[0].card["context"],"Ollama");
            let reply = if calls.fetch_add(1,Ordering::SeqCst)==0 {
                assert_eq!(rows.len(),1);
                assert_eq!(rows[0].card["below"],json!(["model-weights"]));
                json!([{"id":1,"purpose":"开发与工具","kind":"dev"}])
            } else {
                assert!(rows[0].card["branches"].is_array());
                assert_eq!(rows.len(),2);
                assert_eq!(rows[1].item.path,dirs[3]);
                json!([{"id":2,"purpose":"本地权重分片","kind":"dev"},{"id":1,"purpose":"Ollama 模型库","kind":"dev"}])
            };
            Ok(Reply{issue:None,text:reply.to_string(),input:30,output:10})
        });
        assert_eq!(found[&dirs[2]], "Ollama 模型库");
        assert_eq!(found[&dirs[3]], "本地权重分片");
        calls.load(Ordering::SeqCst)
    };
    assert_eq!(run(&scope, true), 2);
    assert_eq!(run(&scope, false), 0);
    // Same direct children and summary, but different branch names on the deep card.
    let index = Arc::get_mut(scope.index.as_mut().unwrap()).unwrap();
    let parent = index.insert(4, "Another".into()).unwrap();
    index.set(
        parent,
        Total {
            bytes: 20 << 20,
            ..Default::default()
        },
    );
    let another = dirs[3].join("Another");
    fs::create_dir(&another).unwrap();
    assert_eq!(run(&scope, true), 2);
    fs::remove_dir(another).unwrap();
    fs::remove_file(cache).unwrap();
    for dir in dirs.iter().rev() {
        fs::remove_dir(dir).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn model_app_and_cache_labels_survive_local_storage_without_cleanup_rights() {
    let privacy = Privacy::new("");
    let rows = json!([{"id":1,"purpose":"视频编辑软件","kind":"apps","advice":"clean"},
                      {"id":2,"purpose":"编译缓存","kind":"cache","advice":"clean"}]);
    let decisions = parse(&rows.to_string(), &privacy);
    for (id, kind) in [(1, Kind::Apps), (2, Kind::Cache)] {
        let saved = Decision::read(&decisions[&id].record(), &privacy).unwrap();
        assert_eq!(saved.kind, Some(kind));
        assert!(saved.advice.is_none());
    }
}

#[test]
fn malformed_batch_does_not_abort_sibling_or_later_waves() {
    use std::sync::atomic::AtomicUsize;
    let root = std::env::temp_dir().join(format!("ai-format-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items: Vec<_> = (1..=60)
        .map(|n| target(&root, &format!("样本{n}")))
        .collect();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let plan = job::Plan {
        config: &Config::default(),
        keep: &KeepList::default(),
        stop: &AtomicBool::new(false),
        scope: Some(&scope),
    };
    let calls = AtomicUsize::new(0);
    let mut identified = 0usize;
    let mut failed = (0usize, 0usize, 0usize, 0usize);
    plan.execute(
        &items,
        |event| match event {
            Event::Identified { .. } => identified += 1,
            Event::Failed {
                count, paths, paid, ..
            } => {
                failed.0 += count;
                failed.1 += paths.len();
                failed.2 += count * usize::from(paid);
                failed.3 += 1;
            }
            Event::NotStarted { count, .. } => dropped(count),
            _ => (),
        },
        None,
        |batch| {
            calls.fetch_add(1, Ordering::SeqCst);
            if batch[0].id == 13 {
                return Ok(Reply {
                    issue: None,
                    text: "not json".into(),
                    input: 6,
                    output: 4,
                });
            }
            let rows: Vec<_> = batch
                .iter()
                .map(|row| json!({"id": row.id, "purpose": "项目文件"}))
                .collect();
            Ok(Reply {
                issue: None,
                text: Value::Array(rows).to_string(),
                input: 6,
                output: 4,
            })
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 5);
    assert_eq!(identified, 48);
    assert_eq!(failed, (12, 12, 12, 1));
    for item in items {
        fs::remove_dir(item.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

fn dropped(_count: usize) {}

#[test]
fn checkpoint_continue_and_retry_only_request_the_selected_states() {
    use crate::ai::checkpoint::{Checkpoint, State};
    use std::sync::atomic::AtomicUsize;
    let root = std::env::temp_dir().join(format!("ai-resume-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items: Vec<_> = (1..=108)
        .map(|n| target(&root, &format!("继续{n}")))
        .collect();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let config = Config::default();
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let cache = root.join("cache.json");
    let checkpoint_path = root.join("checkpoint.json");

    // First pass: wave 1 has one malformed batch (12 paid failures), wave 2
    // has one transport failure (12 failures), wave 3 is left not started.
    let mut checkpoint = Checkpoint::prepare_new(&root, &config, &items, false);
    checkpoint.path = Some(checkpoint_path.clone());
    let first_requests = AtomicUsize::new(0);
    let first = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut checkpoint,
        &items,
        Some(cache.clone()),
        Reuse::Allowed,
        &HashSet::new(),
        |batch| {
            first_requests.fetch_add(1, Ordering::SeqCst);
            if batch[0].id == 13 {
                return Ok(Reply {
                    issue: None,
                    text: "broken".into(),
                    input: 1,
                    output: 1,
                });
            }
            if batch[0].id == 61 {
                return Err("network".into());
            }
            let rows: Vec<_> = batch
                .iter()
                .map(|row| json!({"id": row.id, "purpose": "项目文件"}))
                .collect();
            Ok(Reply {
                issue: None,
                text: Value::Array(rows).to_string(),
                input: 1,
                output: 1,
            })
        },
        |_| (),
    );
    assert_eq!(first_requests.load(Ordering::SeqCst), 8);
    assert_eq!(
        (
            first.total,
            first.identified,
            first.failed,
            first.paid_failed,
            first.not_started
        ),
        (108, 72, 24, 12, 12)
    );
    assert!(first.last_error.is_some());

    // Pre-populate valid cache entries for 5 of the 12 unstarted candidates.
    let cached_items: Vec<_> = items[96..101].to_vec();
    let plan = job::Plan {
        config: &config,
        keep: &keep,
        stop: &stop,
        scope: Some(&scope),
    };
    plan.execute(
        &cached_items,
        |_| (),
        Some(cache.clone()),
        |batch| {
            let rows: Vec<_> = batch
                .iter()
                .map(|row| json!({"id": row.id, "purpose": "已缓存用途"}))
                .collect();
            Ok(Reply {
                issue: None,
                text: Value::Array(rows).to_string(),
                input: 1,
                output: 1,
            })
        },
    );

    // Continue: restore the 5 cached unstarted items and request only the 7
    // remaining unstarted items. Success/failed rows are never requested.
    let mut continued = Checkpoint::load_at(&checkpoint_path, &root, &config).unwrap();
    let continue_requests = AtomicUsize::new(0);
    let continue_paths = std::sync::Mutex::new(HashSet::new());
    let continue_targets = continued.targets(RunMode::Continue);
    assert_eq!(continue_targets.len(), 12);
    let continue_info = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut continued,
        &continue_targets,
        Some(cache.clone()),
        Reuse::Allowed,
        &HashSet::new(),
        |batch| {
            continue_requests.fetch_add(1, Ordering::SeqCst);
            let mut paths = continue_paths.lock().unwrap();
            for row in batch {
                paths.insert(row.item.path.clone());
            }
            let rows: Vec<_> = batch
                .iter()
                .map(|row| json!({"id": row.id, "purpose": "继续项用途"}))
                .collect();
            Ok(Reply {
                issue: None,
                text: Value::Array(rows).to_string(),
                input: 1,
                output: 1,
            })
        },
        |_| (),
    );
    assert_eq!(continue_requests.load(Ordering::SeqCst), 1);
    {
        let paths = continue_paths.lock().unwrap();
        assert_eq!(paths.len(), 7);
        for path in items[..96].iter().map(|e| &e.path) {
            assert!(
                !paths.contains(path),
                "{path:?} was identified/failed before"
            );
        }
        for path in items[101..].iter().map(|e| &e.path) {
            assert!(paths.contains(path));
        }
    }
    assert_eq!(
        (
            continue_info.identified,
            continue_info.cached,
            continue_info.failed,
            continue_info.not_started
        ),
        (84, 5, 24, 0)
    );

    // Retry failed: only the 24 failed candidates are requested; previously
    // identified and cached/unstarted candidates are untouched.
    let mut retried = Checkpoint::load_at(&checkpoint_path, &root, &config).unwrap();
    let retry_requests = AtomicUsize::new(0);
    let retry_paths = std::sync::Mutex::new(HashSet::new());
    let failed_before: HashSet<PathBuf> = retried
        .candidates
        .values()
        .filter(|c| matches!(c.state, State::Failed { .. }))
        .map(|c| c.entry.path.clone())
        .collect();
    let retry_targets = retried.targets(RunMode::RetryFailed);
    assert_eq!(retry_targets.len(), 24);
    let retry_info = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut retried,
        &retry_targets,
        Some(cache.clone()),
        Reuse::Allowed,
        &HashSet::new(),
        |batch| {
            retry_requests.fetch_add(1, Ordering::SeqCst);
            let mut paths = retry_paths.lock().unwrap();
            for row in batch {
                paths.insert(row.item.path.clone());
            }
            let rows: Vec<_> = batch
                .iter()
                .map(|row| json!({"id": row.id, "purpose": "重试用途"}))
                .collect();
            Ok(Reply {
                issue: None,
                text: Value::Array(rows).to_string(),
                input: 1,
                output: 1,
            })
        },
        |_| (),
    );
    assert_eq!(retry_requests.load(Ordering::SeqCst), 2);
    {
        let paths = retry_paths.lock().unwrap();
        assert_eq!(&*paths, &failed_before);
    }
    assert_eq!(
        (
            retry_info.identified,
            retry_info.failed,
            retry_info.not_started
        ),
        (108, 0, 0)
    );
    assert!(retry_info.last_error.is_none());
    let saved = Checkpoint::load_at(&checkpoint_path, &root, &config).unwrap();
    assert!(
        saved
            .candidates
            .values()
            .all(|c| matches!(c.state, State::Identified { .. }))
    );

    fs::remove_file(cache).unwrap();
    fs::remove_file(checkpoint_path).unwrap();
    for item in items {
        fs::remove_dir(item.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn continue_restores_identified_from_cache_without_new_requests() {
    use crate::ai::checkpoint::Checkpoint;
    use std::sync::atomic::AtomicUsize;
    let root = std::env::temp_dir().join(format!("ai-continue-all-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let items: Vec<_> = ["part1", "part2", "remaining"]
        .into_iter()
        .map(|name| target(&root, name))
        .collect();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let config = Config::default();
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let cache = root.join("cache.json");
    let checkpoint_path = root.join("checkpoint.json");
    let reply = |purpose: &str| {
        let purpose = purpose.to_owned();
        move |batch: &[Pending<'_>]| {
            let rows: Vec<_> = batch
                .iter()
                .map(|row| json!({"id": row.id, "purpose": purpose.as_str()}))
                .collect();
            Ok(Reply {
                issue: None,
                text: Value::Array(rows).to_string(),
                input: 1,
                output: 1,
            })
        }
    };
    // First leg: two items identified and written to the decision cache,
    // the third still not started (the state a pause leaves behind).
    let mut checkpoint = Checkpoint::prepare_new(&root, &config, &items, false);
    checkpoint.path = Some(checkpoint_path.clone());
    let first = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut checkpoint,
        &items[..2],
        Some(cache.clone()),
        Reuse::Allowed,
        &HashSet::new(),
        reply("首批用途"),
        |_| (),
    );
    assert_eq!((first.identified, first.not_started), (2, 1));
    // Continue after a restart: every candidate is passed again, identified
    // ones restore from cache, and only the remaining item is requested.
    let mut continued = Checkpoint::load_at(&checkpoint_path, &root, &config).unwrap();
    let all: Vec<_> = continued
        .candidates
        .values()
        .map(|c| c.entry.clone())
        .collect();
    let skip = continued.skip_requests(Reuse::Allowed, RunMode::Continue);
    assert_eq!(skip.len(), 2);
    let requests = AtomicUsize::new(0);
    let requested = std::sync::Mutex::new(Vec::new());
    let mut identified_paths = Vec::new();
    let info = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut continued,
        &all,
        Some(cache.clone()),
        Reuse::Allowed,
        &skip,
        |batch| {
            requests.fetch_add(1, Ordering::SeqCst);
            requested
                .lock()
                .unwrap()
                .extend(batch.iter().map(|row| row.item.path.clone()));
            reply("续跑用途")(batch)
        },
        |event| {
            if let Event::Identified { path, .. } = event {
                identified_paths.push(path);
            }
        },
    );
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    assert_eq!(
        requested.lock().unwrap().as_slice(),
        [items[2].path.clone()].as_slice()
    );
    // One unified result set: the paused leg's items are restored, not lost
    // and not re-requested.
    assert_eq!(identified_paths.len(), 3);
    for item in &items {
        assert!(identified_paths.contains(&item.path));
    }
    assert_eq!((info.identified, info.not_started), (3, 0));
    let _ = fs::remove_file(cache);
    let _ = fs::remove_file(checkpoint_path);
    for item in items {
        fs::remove_dir(item.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn stale_cache_labels_are_rejected_but_valid_structured_labels_are_reused() {
    let root = std::env::temp_dir();
    let make = |path: &str| -> Entry {
        let path = root.join(path);
        Entry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            is_dir: true,
            size: 10,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        }
    };
    let yarn = make("yarn");
    let yarn_path = Path::new(r"D:\Users\u\AppData\Local\Yarn\Cache");
    let yarn = Entry {
        path: yarn_path.to_owned(),
        name: "Cache".into(),
        ..yarn
    };
    assert!(stale_decision(
        &yarn,
        &Decision {
            purpose: "应用版本 6 的缓存数据".into(),
            ..Default::default()
        }
    ));
    assert!(!stale_decision(
        &yarn,
        &Decision {
            purpose: "Yarn 包缓存".into(),
            ..Default::default()
        }
    ));
    let gradle = Entry {
        path: Path::new(r"D:\Users\u\.gradle\caches\8.13\transforms").to_owned(),
        name: "transforms".into(),
        ..yarn.clone()
    };
    assert!(stale_decision(
        &gradle,
        &Decision {
            purpose: "机器学习数据转换脚本目录".into(),
            ..Default::default()
        }
    ));
    assert!(!stale_decision(
        &gradle,
        &Decision {
            purpose: "Gradle 依赖转换缓存".into(),
            ..Default::default()
        }
    ));
    let venv = Entry {
        path: Path::new(r"D:\Users\u\.agentsanywhere\bridge\connector-venv\Scripts").to_owned(),
        name: "Scripts".into(),
        ..yarn.clone()
    };
    assert!(stale_decision(
        &venv,
        &Decision {
            purpose: "带应用标记的脚本源码目录".into(),
            ..Default::default()
        }
    ));
    assert!(stale_decision(
        &venv,
        &Decision {
            purpose: "开发工程与源码".into(),
            ..Default::default()
        }
    ));
    assert!(!stale_decision(
        &venv,
        &Decision {
            purpose: "Python 虚拟环境".into(),
            ..Default::default()
        }
    ));
    let qclaw = Entry {
        path: Path::new(r"D:\Users\u\AppData\Roaming\QClaw\Cache").to_owned(),
        name: "Cache".into(),
        ..yarn.clone()
    };
    assert!(stale_decision(
        &qclaw,
        &Decision {
            purpose: "浏览器缓存数据".into(),
            ..Default::default()
        }
    ));
}

#[test]
fn legacy_cache_records_restore_valid_labels_but_reject_stale_ones() {
    use crate::ai::evidence::{indexed_sample_display, legacy_card};
    use crate::index::{Index, Total};
    let root = std::env::temp_dir().join(format!("ai-legacy-{}", std::process::id()));
    let cache_dir = root.join("Yarn").join("Cache");
    fs::create_dir_all(&cache_dir).unwrap();
    let mut index = Index::new(&root);
    let yarn = index.insert(0, "Yarn".into()).unwrap();
    let cache_entry = index.insert(yarn, "Cache".into()).unwrap();
    index.set(
        cache_entry,
        Total {
            bytes: 12 << 20,
            ..Default::default()
        },
    );
    let scope = Scope {
        root: root.clone(),
        index: Some(Arc::new(index)),
        excluded: Vec::new(),
    };
    let privacy = Privacy::new("");
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let config = Config::default();
    let item = Entry {
        path: cache_dir.clone(),
        name: "Cache".into(),
        is_dir: true,
        size: 12 << 20,
        complete: true,
        modified: None,
        kind: Kind::Other,
        advice: Advice::Review,
    };
    let card = indexed_sample_display(&scope, &item, &keep, &privacy, &stop, false).unwrap();
    assert_eq!(card["context"], "Yarn");
    let legacy = legacy_card(&scope, &item, &privacy, &card).unwrap();
    assert!(legacy.get("context").is_none());
    let legacy_key = cache::fingerprint(&config, &item, &legacy);
    let new_key = cache::fingerprint(&config, &item, &card);
    assert_ne!(legacy_key, new_key);
    let cache_file = root.join("cache.json");
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let valid = Decision {
        purpose: "Yarn 包缓存".into(),
        kind: Some(Kind::Dev),
        ..Default::default()
    };
    fs::write(
        &cache_file,
        json!([[legacy_key.clone(), now, valid.record()]]).to_string(),
    )
    .unwrap();
    let restored = restore_from(
        &config,
        std::slice::from_ref(&item),
        &keep,
        &stop,
        &scope,
        Some(cache_file.clone()),
    );
    assert_eq!(restored.get(&cache_dir), Some(&valid));
    let stale = Decision {
        purpose: "应用版本 6 的缓存数据".into(),
        ..Default::default()
    };
    fs::write(
        &cache_file,
        json!([[legacy_key, now, stale.record()]]).to_string(),
    )
    .unwrap();
    assert!(
        restore_from(
            &config,
            std::slice::from_ref(&item),
            &keep,
            &stop,
            &scope,
            Some(cache_file.clone())
        )
        .is_empty()
    );
    fs::remove_file(cache_file).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn protected_display_restores_valid_cached_purpose_without_unlocking() {
    use crate::ai::evidence::indexed_sample;
    use crate::index::{Index, Total};
    let root = std::env::temp_dir().join(format!("ai-protected-{}", std::process::id()));
    let codex = root.join(".codex");
    let cache_dir = codex.join("cache");
    fs::create_dir_all(&cache_dir).unwrap();
    let mut index = Index::new(&root);
    let codex_id = index.insert(0, ".codex".into()).unwrap();
    let cache_id = index.insert(codex_id, "cache".into()).unwrap();
    let mut total = Total {
        bytes: 12 << 20,
        ..Default::default()
    };
    total
        .facts
        .observe(std::ffi::OsStr::new(".git"), true, None);
    index.set(cache_id, total);
    let scope = Scope {
        root: root.clone(),
        index: Some(Arc::new(index)),
        excluded: Vec::new(),
    };
    let privacy = Privacy::new("");
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let config = Config::default();
    let item = Entry {
        path: cache_dir.clone(),
        name: "cache".into(),
        is_dir: true,
        size: 12 << 20,
        complete: true,
        modified: None,
        kind: Kind::Dev,
        advice: Advice::Protected,
    };
    let facts = scope
        .index
        .as_deref()
        .unwrap()
        .get(&cache_dir)
        .unwrap()
        .facts;
    assert_eq!(crate::insight::classify(&item, &facts).1, Advice::Protected);
    assert!(indexed_sample(&scope, &item, &keep, &privacy, &stop, false).is_none());
    let card =
        super::evidence::indexed_sample_display(&scope, &item, &keep, &privacy, &stop, false)
            .unwrap();
    let key = cache::fingerprint(&config, &item, &card);
    let cache_file = root.join("cache.json");
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let decision = Decision {
        purpose: "Codex 临时目录".into(),
        kind: Some(Kind::Dev),
        ..Default::default()
    };
    fs::write(
        &cache_file,
        json!([[key, now, decision.record()]]).to_string(),
    )
    .unwrap();
    let restored = restore_from(
        &config,
        std::slice::from_ref(&item),
        &keep,
        &stop,
        &scope,
        Some(cache_file.clone()),
    );
    assert_eq!(restored.get(&cache_dir), Some(&decision));
    fs::remove_file(cache_file).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn evidence_exposes_source_context_and_sanitized_numeric_owner() {
    use crate::ai::evidence::indexed_sample;
    use crate::index::{Index, Total};
    let root = std::env::temp_dir().join(format!("ai-evidence-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    for path in [
        "Yarn/Cache/v6",
        ".gradle/caches/transforms",
        "JetBrains/PyCharm 2025.3.1/plugins/idea",
        "WeGameApps/rail_apps/无畏契约（异变轮战上线） (2001715)/live",
        "connector-venv/Scripts",
        "connector-venv/Lib",
    ] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    let mut index = Index::new(&root);
    let root_id = 0usize;
    let insert = |index: &mut Index, parent, name: &str, bytes: u64, files: &[&str]| {
        let id = index.insert(parent, name.into()).unwrap();
        let mut total = Total {
            bytes,
            ..Default::default()
        };
        for file in files {
            total.facts.observe(file.as_ref(), false, None);
        }
        index.set(id, total);
        id
    };
    let yarn = insert(&mut index, root_id, "Yarn", 12 << 20, &[]);
    let cache = insert(&mut index, yarn, "Cache", 12 << 20, &[]);
    insert(&mut index, cache, "v6", 12 << 20, &[]);
    let gradle = insert(&mut index, root_id, ".gradle", 12 << 20, &[]);
    let caches = insert(&mut index, gradle, "caches", 12 << 20, &[]);
    insert(&mut index, caches, "transforms", 12 << 20, &[]);
    let jb = insert(&mut index, root_id, "JetBrains", 12 << 20, &[]);
    let py = insert(&mut index, jb, "PyCharm 2025.3.1", 12 << 20, &[]);
    let plugins = insert(&mut index, py, "plugins", 12 << 20, &[]);
    insert(&mut index, plugins, "idea", 12 << 20, &[]);
    let wg = insert(&mut index, root_id, "WeGameApps", 12 << 20, &[]);
    let rail = insert(&mut index, wg, "rail_apps", 12 << 20, &[]);
    let game_name = "无畏契约（异变轮战上线） (2001715)";
    let game = insert(&mut index, rail, game_name, 12 << 20, &[]);
    let live = insert(&mut index, game, "live", 12 << 20, &[]);
    let venv = insert(
        &mut index,
        root_id,
        "connector-venv",
        12 << 20,
        &["pyvenv.cfg"],
    );
    let scripts = insert(&mut index, venv, "Scripts", 12 << 20, &["python.exe"]);
    let _lib = insert(&mut index, venv, "Lib", 12 << 20, &[]);
    let scope = Scope {
        root: root.clone(),
        index: Some(Arc::new(index)),
        excluded: Vec::new(),
    };
    let privacy = Privacy::new("");
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let entry = |path: PathBuf, name: &str| Entry {
        path,
        name: name.into(),
        is_dir: true,
        size: 12 << 20,
        complete: true,
        modified: None,
        kind: Kind::Other,
        advice: Advice::Review,
    };
    let card = |path: PathBuf, name: &str| {
        indexed_sample(&scope, &entry(path, name), &keep, &privacy, &stop, false).unwrap()
    };
    let y = card(root.join("Yarn").join("Cache"), "Cache");
    assert_eq!(y["context"], json!("Yarn"));
    let g = card(root.join(".gradle").join("caches"), "caches");
    assert_eq!(g["context"], json!("Gradle"));
    let j = card(
        root.join("JetBrains")
            .join("PyCharm 2025.3.1")
            .join("plugins"),
        "plugins",
    );
    assert_eq!(j["context"], json!("PyCharm"));
    let w = card(
        root.join("WeGameApps")
            .join("rail_apps")
            .join(game_name)
            .join("live"),
        "live",
    );
    assert_eq!(w["context"], json!("WeGame"));
    assert_eq!(w["owner"], json!("无畏契约（异变轮战上线）"));
    assert!(!w.to_string().contains("2001715"));
    let own_game = card(
        root.join("WeGameApps").join("rail_apps").join(game_name),
        game_name,
    );
    assert_eq!(own_game["name"], json!("无畏契约（异变轮战上线）"));
    let p = card(root.join("connector-venv"), "connector-venv");
    assert!(
        p["markers"]
            .as_array()
            .unwrap()
            .contains(&json!("python-env"))
    );
    let s = card(root.join("connector-venv").join("Scripts"), "Scripts");
    assert_eq!(s["context"], json!("PythonEnv"));
    let _ = live;
    let _ = scripts;
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn expired_cache_records_never_restore() {
    // Restart-recovery expiry pin: a record whose timestamp is past
    // the cache TTL is dropped at open time, so neither the panel nor
    // a page can revive it as a fresh analysis. The same record with
    // a current timestamp restores normally (control).
    let dir = std::env::temp_dir().join(format!("cache-expiry-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("decisions.json");
    let config = Config::default();
    let item = Entry {
        path: PathBuf::from(r"Q:\资料库"),
        name: "资料库".into(),
        is_dir: true,
        size: 2048,
        complete: true,
        modified: None,
        kind: Kind::Other,
        advice: Advice::Review,
    };
    let key = cache::fingerprint(&config, &item, &json!({"types": {"jpg": 1}}));
    let row = json!({
        "purpose": "摄影作品归档",
        "kind": "media",
        "advice": "review",
        "reason": "包含图片文件",
        "risk": "",
        "impact": "删除可能丢失照片"
    });
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let privacy = Privacy::new("");
    fs::write(&path, json!([[key, now, row]]).to_string()).unwrap();
    let fresh = cache::Cache::open(Some(path.clone()), &privacy);
    assert_eq!(
        fresh.get(&key).map(|d| d.purpose.as_str()),
        Some("摄影作品归档")
    );
    // Backdate the identical record far past the 30-day TTL.
    let expired = json!([[key, 1, row]]);
    fs::write(&path, expired.to_string()).unwrap();
    let stale = cache::Cache::open(Some(path.clone()), &privacy);
    assert!(stale.get(&key).is_none());
    assert!(stale.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn numeric_name_sanitization_keeps_privacy_rejections() {
    let privacy = Privacy::new("");
    assert_eq!(
        privacy
            .name(Path::new("无畏契约（异变轮战上线） (2001715)"))
            .as_deref(),
        Some("无畏契约（异变轮战上线）")
    );
    for bad in [
        "13800138000",
        "doc 13800138000",
        "user@example.test",
        "sk-synthetic123",
        "192.168.1.1",
    ] {
        assert!(privacy.name(Path::new(bad)).is_none(), "{bad}");
    }
}

#[test]
fn published_ledger_separates_publication_from_response_cache_and_scope() {
    use crate::ai::published::{self, Published};

    let root = std::env::temp_dir().join(format!("published-ledger-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let item = Entry {
        path: root.join("Cache"),
        name: "Cache".into(),
        is_dir: true,
        size: 100,
        complete: true,
        modified: None,
        kind: Kind::Other,
        advice: Advice::Review,
    };
    fs::create_dir(&item.path).unwrap();
    fs::write(item.path.join("data.txt"), b"fixture").unwrap();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let config = Config::default();
    let privacy = Privacy::new("");
    let now = published::now_secs();
    let card =
        super::evidence::indexed_sample_display(&scope, &item, &keep, &privacy, &stop, false)
            .unwrap();
    let key = cache::fingerprint(&config, &item, &card);
    let old = Decision {
        purpose: "浏览器缓存".into(),
        kind: Some(Kind::Cache),
        advice: Some(Advice::Clean),
        reason: "可重新生成的缓存".into(),
        impact: "之后需要重新下载".into(),
        ..Default::default()
    };
    let newer = Decision {
        purpose: "旧版缓存".into(),
        ..old.clone()
    };
    let ledger_path = root.join("published.json");
    let response_path = root.join("responses.json");

    // Response cache has a complete answer (as after a paused/cancelled leg),
    // but without a publication ledger it must never auto-restore.
    fs::write(
        &response_path,
        json!([[key.clone(), now, old.record()]]).to_string(),
    )
    .unwrap();
    let response_cache = cache::Cache::open(Some(response_path.clone()), &privacy);
    assert!(response_cache.get(&key).is_some());
    let empty = Published::open(None, &privacy, now);
    assert!(empty.is_empty());
    assert!(
        empty
            .restore(
                &config,
                std::slice::from_ref(&item),
                &keep,
                &stop,
                &scope,
                &privacy
            )
            .is_empty()
    );

    // A natural publication records the complete decision; deeper
    // fingerprints must still be verifiable against current evidence.
    let wrong_deep = "a".repeat(64);
    let updates = HashMap::from([(item.path.clone(), old.clone())]);
    let pending = HashSet::new();
    let mut keys = HashMap::from([(item.path.clone(), (key.clone(), Some(wrong_deep.clone())))]);
    published::record_at(Some(&ledger_path), &root, &updates, &pending, &keys, now);
    let ledger = Published::open(Some(&ledger_path), &privacy, now + 1);
    assert!(
        ledger
            .restore(
                &config,
                std::slice::from_ref(&item),
                &keep,
                &stop,
                &scope,
                &privacy
            )
            .is_empty()
    );
    keys.insert(item.path.clone(), (key.clone(), None));
    published::record_at(
        Some(&ledger_path),
        &root,
        &updates,
        &pending,
        &keys,
        now + 2,
    );
    let ledger = Published::open(Some(&ledger_path), &privacy, now + 3);
    assert!(ledger.has_candidates(&root, std::slice::from_ref(&item)));
    let hits = ledger.restore(
        &config,
        std::slice::from_ref(&item),
        &keep,
        &stop,
        &scope,
        &privacy,
    );
    assert_eq!(hits.get(&item.path), Some(&old));

    // Reclassifying with a different provider/config invalidates recovery.
    let mut other = config.clone();
    other.model.push_str("-other");
    assert!(
        ledger
            .restore(
                &other,
                std::slice::from_ref(&item),
                &keep,
                &stop,
                &scope,
                &privacy
            )
            .is_empty()
    );

    // A cancelled re-run may overwrite the response cache, but the ledger
    // still holds the last valid complete publication.
    fs::write(
        &response_path,
        json!([[key.clone(), now + 4, newer.record()]]).to_string(),
    )
    .unwrap();
    let ledger = Published::open(Some(&ledger_path), &privacy, now + 5);
    let hits = ledger.restore(
        &config,
        std::slice::from_ref(&item),
        &keep,
        &stop,
        &scope,
        &privacy,
    );
    assert_eq!(hits[&item.path], old);

    // A newer publication that leaves the item pending drops the stale
    // complete record; a child publication never opens its parent page.
    published::record_at(
        Some(&ledger_path),
        &root,
        &HashMap::new(),
        &HashSet::from([item.path.clone()]),
        &HashMap::new(),
        now + 6,
    );
    assert!(
        Published::open(Some(&ledger_path), &privacy, now + 7)
            .restore(
                &config,
                std::slice::from_ref(&item),
                &keep,
                &stop,
                &scope,
                &privacy
            )
            .is_empty()
    );
    published::record_at(
        Some(&ledger_path),
        &root,
        &updates,
        &pending,
        &keys,
        now + 8,
    );
    let parent_scope = Scope {
        root: root.parent().unwrap().to_path_buf(),
        index: None,
        excluded: Vec::new(),
    };
    assert!(
        Published::open(Some(&ledger_path), &privacy, now + 9)
            .restore(
                &config,
                std::slice::from_ref(&item),
                &keep,
                &stop,
                &parent_scope,
                &privacy
            )
            .is_empty()
    );

    // TTL expiry still applies to the persisted published index.
    let expired = now + 8 + 30 * 86_400 + 1;
    assert!(Published::open(Some(&ledger_path), &privacy, expired).is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn archive_pair_flip_invalidates_fingerprint_cache_and_published_restore() {
    use crate::ai::evidence::{indexed_sample_display, legacy_card};
    use crate::ai::published::{self, Published};
    use std::io::Write as _;

    let root = std::env::temp_dir().join(format!("ai-archive-pair-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let pair = root.join("Pair");
    fs::create_dir_all(pair.join("sub")).unwrap();
    let a: &[u8] = b"CONTENT-A-0001";
    let b: &[u8] = b"CONTENT-B-0002";
    fs::write(pair.join("a.txt"), a).unwrap();
    fs::write(pair.join("sub/b.txt"), b).unwrap();
    {
        let mut zw = zip::ZipWriter::new(fs::File::create(root.join("Pair.zip")).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("a.txt", opts).unwrap();
        zw.write_all(a).unwrap();
        zw.start_file("sub/b.txt", opts).unwrap();
        zw.write_all(b).unwrap();
        zw.finish().unwrap();
    }
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: vec![],
    };
    let privacy = Privacy::new("");
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let config = Config::default();
    let item = Entry {
        path: pair.clone(),
        name: "Pair".into(),
        is_dir: true,
        size: 100,
        complete: true,
        modified: None,
        kind: Kind::Other,
        advice: Advice::Review,
    };

    let card = indexed_sample_display(&scope, &item, &keep, &privacy, &stop, false).unwrap();
    assert_eq!(card["archive_pair"]["comparison"], "identical_content");
    assert_eq!(card["archive_pair"]["matched"], 2);
    let key = cache::fingerprint(&config, &item, &card);

    // Final prompt carries the evidence, never content/member/absolute path.
    assert!(SYSTEM.contains("archive_pair"));
    let mut pending_card = card.clone();
    pending_card["id"] = json!(1);
    let text = prompt(&[Pending {
        item: &item,
        id: 1,
        key: key.clone(),
        card: pending_card,
        stamp: ObjectStamp::from_entry(&item),
    }]);
    assert!(text.contains("identical_content"));
    assert!(!text.contains("CONTENT-A"));
    assert!(!text.contains("Pair.zip"));
    assert!(!text.contains(&root.display().to_string()));

    let now = published::now_secs();
    let decision = Decision {
        purpose: "副本目录".into(),
        kind: Some(Kind::Cache),
        advice: Some(Advice::Clean),
        reason: "离线夹具".into(),
        impact: "夹具影响".into(),
        ..Default::default()
    };
    let cache_file = root.join("responses.json");
    fs::write(
        &cache_file,
        json!([[key.clone(), now, decision.record()]]).to_string(),
    )
    .unwrap();
    assert_eq!(
        restore_from(
            &config,
            std::slice::from_ref(&item),
            &keep,
            &stop,
            &scope,
            Some(cache_file.clone())
        ),
        HashMap::from([(item.path.clone(), decision.clone())])
    );
    let ledger_path = root.join("published.json");
    published::record_at(
        Some(&ledger_path),
        &root,
        &HashMap::from([(item.path.clone(), decision.clone())]),
        &HashSet::new(),
        &HashMap::from([(item.path.clone(), (key.clone(), None))]),
        now,
    );
    assert_eq!(
        Published::open(Some(&ledger_path), &privacy, now)
            .restore(
                &config,
                std::slice::from_ref(&item),
                &keep,
                &stop,
                &scope,
                &privacy
            )
            .get(&item.path),
        Some(&decision)
    );

    // Same name, same size, different bytes; Entry unchanged.
    fs::write(pair.join("sub/b.txt"), b"CONTENT-X-0003").unwrap();
    let flipped = indexed_sample_display(&scope, &item, &keep, &privacy, &stop, false).unwrap();
    assert_eq!(flipped["archive_pair"]["comparison"], "mismatch");
    assert_eq!(flipped["archive_pair"]["changed"], 1);
    assert_ne!(cache::fingerprint(&config, &item, &flipped), key);

    // legacy_card must not strip archive_pair into a stale-hit bypass.
    let legacy = legacy_card(&scope, &item, &privacy, &flipped).unwrap();
    assert_eq!(legacy["archive_pair"]["comparison"], "mismatch");
    assert_ne!(cache::fingerprint(&config, &item, &legacy), key);

    assert!(
        restore_from(
            &config,
            std::slice::from_ref(&item),
            &keep,
            &stop,
            &scope,
            Some(cache_file)
        )
        .is_empty()
    );
    assert!(
        Published::open(Some(&ledger_path), &privacy, now)
            .restore(
                &config,
                std::slice::from_ref(&item),
                &keep,
                &stop,
                &scope,
                &privacy
            )
            .is_empty()
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn file_candidates_run_and_cache_as_independent_items() {
    use super::evidence::{file_candidate, indexed_sample_display};
    use super::published::Published;
    use std::sync::Arc;
    let base = std::env::temp_dir().join(format!("file-ai-job-{}", std::process::id()));
    let root = base.join("downloads");
    fs::create_dir_all(&root).unwrap();
    let mib = 1024 * 1024;
    let make = |name: &str, size: u64| {
        let path = root.join(name);
        let file = fs::File::create(&path).unwrap();
        file.set_len(size).unwrap();
        let meta = fs::symlink_metadata(&path).unwrap();
        let mut entry = Entry {
            name: name.to_owned(),
            path,
            is_dir: false,
            size: meta.len(),
            complete: true,
            modified: meta.modified().ok(),
            kind: Kind::Other,
            advice: Advice::Review,
        };
        (entry.kind, entry.advice, _) = crate::model::analyze(&entry);
        entry
    };
    let archive = make("archive.zip", mib + 11);
    let installer = make("setup.msi", mib + 17);
    let keep = KeepList::default();
    assert!(file_candidate(&archive, &keep));
    assert!(file_candidate(&installer, &keep));
    assert!(!archive.is_dir && !installer.is_dir);
    let scope = Scope {
        root: root.clone(),
        index: Some(Arc::new(crate::scan::Index::new(&root))),
        excluded: Vec::new(),
    };
    let config = Config::default();
    let stop = AtomicBool::new(false);
    let plan = job::Plan {
        config: &config,
        keep: &keep,
        stop: &stop,
        scope: Some(&scope),
    };
    let cache_path = base.join("responses.json");
    let items = vec![archive.clone(), installer.clone()];
    let mut first = Vec::new();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    plan.execute(
        &items,
        |ev| first.push(ev),
        Some(cache_path.clone()),
        |batch| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert_eq!(batch.len(), 2);
            let text = prompt(batch);
            assert!(text.contains("\"kind\":\"file\""), "{text}");
            assert!(text.contains("\"type\":\"archive\""), "{text}");
            assert!(text.contains("\"type\":\"installer\""), "{text}");
            assert!(!text.contains(root.to_string_lossy().as_ref()));
            assert!(!text.contains("1048576") && !text.contains("1048590"));
            let rows: Vec<Value> = batch
                .iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "purpose": "下载的安装包或压缩包",
                        "kind": "installers",
                        "advice": "suggested",
                        "reason": "下载区域的大文件",
                        "impact": "核对是否仍需离线安装"
                    })
                })
                .collect();
            Ok(Reply {
                issue: None,
                text: json!({"items": rows}).to_string(),
                input: 20,
                output: 8,
            })
        },
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let identified: Vec<_> = first
        .iter()
        .filter_map(|ev| match ev {
            Event::Identified {
                path,
                decision,
                cached,
                entry,
                ..
            } if !cached && !entry.is_dir && decision.is_complete() => {
                Some((path.clone(), entry.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(identified.len(), 2);
    assert!(identified.iter().any(|(p, _)| p == &archive.path));
    assert!(identified.iter().any(|(p, _)| p == &installer.path));
    assert!(first.iter().all(|ev| !matches!(ev, Event::Failed { .. })));
    let cache_text = fs::read_to_string(&cache_path).unwrap();
    assert!(!cache_text.contains(root.to_string_lossy().as_ref()));
    assert!(!cache_text.contains("archive.zip"));

    let mut second = Vec::new();
    plan.execute(
        &items,
        |ev| second.push(ev),
        Some(cache_path.clone()),
        |_| panic!("a completed file answer must be reused without a second request"),
    );
    let cached: Vec<_> = second
        .iter()
        .filter_map(|ev| match ev {
            Event::Identified {
                path, cached: true, ..
            } => Some(path.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(cached.len(), 2);
    assert!(second.iter().all(|ev| !matches!(ev, Event::Failed { .. })));

    let checkpoint = crate::ai::checkpoint::Checkpoint::prepare_new(&root, &config, &items, false);
    assert_eq!(checkpoint.info().total, 2);
    assert!(checkpoint.candidates.values().all(|c| !c.entry.is_dir));

    // Published ledger restores a file only inside the scope that published
    // it; the parent folder scope and a sibling scope never substitute it.
    let privacy = Privacy::new(&config.api_key);
    let card = indexed_sample_display(&scope, &archive, &keep, &privacy, &stop, false).unwrap();
    let key = cache::fingerprint(&config, &archive, &card);
    let decision = Decision {
        purpose: "下载的安装包或压缩包".into(),
        kind: Some(Kind::Installers),
        advice: Some(Advice::Suggested),
        reason: "下载区域的大文件".into(),
        impact: "核对是否仍需离线安装".into(),
        ..Default::default()
    };
    let ledger_path = base.join("published.json");
    let now = published::now_secs();
    published::record_at(
        Some(&ledger_path),
        &root,
        &HashMap::from([(archive.path.clone(), decision.clone())]),
        &HashSet::new(),
        &HashMap::from([(archive.path.clone(), (key, None))]),
        now,
    );
    let ledger = Published::open(Some(&ledger_path), &privacy, now);
    assert!(ledger.has_candidates(&root, std::slice::from_ref(&archive)));
    assert_eq!(
        ledger
            .restore(
                &config,
                std::slice::from_ref(&archive),
                &keep,
                &stop,
                &scope,
                &privacy,
            )
            .get(&archive.path),
        Some(&decision)
    );
    let parent_scope = Scope {
        root: base.clone(),
        index: Some(Arc::new(crate::scan::Index::new(&base))),
        excluded: Vec::new(),
    };
    assert!(
        ledger
            .restore(
                &config,
                std::slice::from_ref(&archive),
                &keep,
                &stop,
                &parent_scope,
                &privacy,
            )
            .is_empty()
    );

    let _ = fs::remove_dir_all(&base);
}

#[cfg(windows)]
#[test]
fn file_candidates_cache_and_published_reject_same_size_same_time_replacement() {
    use super::evidence::indexed_sample_display;
    use super::published::{self, Published};
    use std::sync::Arc;
    let base = std::env::temp_dir().join(format!("file-identity-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let root = base.join("downloads");
    fs::create_dir_all(&root).unwrap();
    let mib = 1024 * 1024;
    let entry_for = |path: &Path| {
        let meta = fs::symlink_metadata(path).unwrap();
        let mut entry = Entry {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            is_dir: false,
            size: meta.len(),
            complete: true,
            modified: meta.modified().ok(),
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let (kind, advice, _) = crate::model::analyze(&entry);
        entry.kind = kind;
        entry.advice = advice;
        entry
    };
    let make = |name: &str, size: u64| {
        let path = root.join(name);
        let file = fs::File::create(&path).unwrap();
        file.set_len(size).unwrap();
        path
    };
    let archive_path = make("archive.zip", mib + 11);
    let installer_path = make("setup.msi", mib + 17);
    let archive = entry_for(&archive_path);
    let installer = entry_for(&installer_path);
    let old_modified = fs::symlink_metadata(&archive_path)
        .unwrap()
        .modified()
        .unwrap();
    let scope = Scope {
        root: root.clone(),
        index: Some(Arc::new(crate::scan::Index::new(&root))),
        excluded: Vec::new(),
    };
    let config = Config::default();
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let privacy = Privacy::new(&config.api_key);
    let cache_path = base.join("responses.json");
    let plan = job::Plan {
        config: &config,
        keep: &keep,
        stop: &stop,
        scope: Some(&scope),
    };
    let items = vec![archive.clone(), installer.clone()];
    let mut first = Vec::new();
    plan.execute(
        &items,
        |event| {
            if let Event::Identified {
                path,
                cached,
                decision,
                ..
            } = event
            {
                first.push((path, cached, decision));
            }
        },
        Some(cache_path.clone()),
        |batch| {
            let rows: Vec<Value> = batch
                .iter()
                .map(|row| {
                    json!({
                        "id": row.id,
                        "purpose": "下载的安装包或压缩包",
                        "kind": "installers",
                        "advice": "suggested",
                        "reason": "下载区域的大文件",
                        "impact": "核对是否仍需离线安装"
                    })
                })
                .collect();
            Ok(Reply {
                issue: None,
                text: json!({"items": rows}).to_string(),
                input: 1,
                output: 1,
            })
        },
    );
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|(_, cached, _)| !cached));
    let old_decision = first
        .iter()
        .find(|(path, _, _)| path == &archive_path)
        .unwrap()
        .2
        .clone();

    let card_archive =
        indexed_sample_display(&scope, &archive, &keep, &privacy, &stop, false).unwrap();
    let key_archive = cache::fingerprint(&config, &archive, &card_archive);
    let card_installer =
        indexed_sample_display(&scope, &installer, &keep, &privacy, &stop, false).unwrap();
    let key_installer = cache::fingerprint(&config, &installer, &card_installer);
    let ledger_path = base.join("published.json");
    let now = published::now_secs();
    published::record_at_stamped(
        Some(&ledger_path),
        &root,
        &HashMap::from([
            (archive_path.clone(), old_decision.clone()),
            (installer_path.clone(), old_decision.clone()),
        ]),
        &HashSet::new(),
        &HashMap::from([
            (archive_path.clone(), (key_archive, None)),
            (installer_path.clone(), (key_installer, None)),
        ]),
        Some(&HashMap::from([
            (
                archive_path.clone(),
                ObjectStamp::probe(&archive_path).unwrap(),
            ),
            (
                installer_path.clone(),
                ObjectStamp::probe(&installer_path).unwrap(),
            ),
        ])),
        now,
    );
    let ledger = Published::open(Some(&ledger_path), &privacy, now);
    assert_eq!(
        ledger
            .restore(&config, &items, &keep, &stop, &scope, &privacy)
            .len(),
        2
    );

    // Same path, same exact size, same restored modification time; a newly
    // created file has a different local object identity.
    fs::remove_file(&archive_path).unwrap();
    let replacement = fs::File::create(&archive_path).unwrap();
    replacement.set_len(mib + 11).unwrap();
    drop(replacement);
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&archive_path)
        .unwrap();
    file.set_modified(old_modified).unwrap();
    drop(file);
    let archive_new = entry_for(&archive_path);
    assert_eq!(archive_new.size, archive.size);
    assert_eq!(archive_new.modified, archive.modified);

    let mut second = Vec::new();
    let requested = std::sync::Mutex::new(Vec::new());
    plan.execute(
        &[archive_new.clone(), installer.clone()],
        |event| {
            if let Event::Identified { path, cached, .. } = event {
                second.push((path, cached));
            }
        },
        Some(cache_path.clone()),
        |batch| {
            requested
                .lock()
                .unwrap()
                .extend(batch.iter().map(|row| row.item.path.clone()));
            let rows: Vec<Value> = batch
                .iter()
                .map(|row| {
                    json!({
                        "id": row.id,
                        "purpose": "新文件判定结果",
                        "kind": "installers",
                        "advice": "suggested",
                        "reason": "新文件内容依据",
                        "impact": "新文件内容影响"
                    })
                })
                .collect();
            Ok(Reply {
                issue: None,
                text: json!({"items": rows}).to_string(),
                input: 1,
                output: 1,
            })
        },
    );
    assert_eq!(
        requested.lock().unwrap().as_slice(),
        [archive_path.clone()].as_slice()
    );
    assert!(
        second
            .iter()
            .any(|(path, cached)| path == &archive_path && !*cached)
    );
    assert!(
        second
            .iter()
            .any(|(path, cached)| path == &installer_path && *cached)
    );
    let cache_text = fs::read_to_string(&cache_path).unwrap();
    assert!(!cache_text.contains(root.to_string_lossy().as_ref()));
    assert!(!cache_text.contains("archive.zip"));

    let hits = Published::open(Some(&ledger_path), &privacy, now).restore(
        &config,
        &[archive_new, installer],
        &keep,
        &stop,
        &scope,
        &privacy,
    );
    assert!(!hits.contains_key(&archive_path));
    assert!(hits.contains_key(&installer_path));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn old_checkpoint_file_metadata_change_requests_again_on_new_and_continue() {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    let base = std::env::temp_dir().join(format!("file-resume-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let root = base.join("downloads");
    fs::create_dir_all(&root).unwrap();
    let mib = 1024 * 1024;
    let file = root.join("patch.zip");
    let handle = fs::File::create(&file).unwrap();
    handle.set_len(mib + 11).unwrap();
    drop(handle);
    let entry_for = |path: &Path| {
        let meta = fs::symlink_metadata(path).unwrap();
        let mut entry = Entry {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            is_dir: false,
            size: meta.len(),
            complete: true,
            modified: meta.modified().ok(),
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let (kind, advice, _) = crate::model::analyze(&entry);
        entry.kind = kind;
        entry.advice = advice;
        entry
    };
    let old_entry = entry_for(&file);
    let old_modified = old_entry.modified.unwrap();
    let scope = Scope {
        root: root.clone(),
        index: None,
        excluded: Vec::new(),
    };
    let config = Config::default();
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let cache_old = base.join("cache-old.json");
    let checkpoint_path = base.join("checkpoint.json");
    let reply = |purpose: &'static str| {
        move |batch: &[Pending<'_>]| {
            let rows: Vec<Value> = batch
                .iter()
                .map(|row| {
                    json!({
                        "id": row.id,
                        "purpose": purpose,
                        "kind": "installers",
                        "advice": "suggested",
                        "reason": "下载区域的大文件",
                        "impact": "核对是否仍需离线安装"
                    })
                })
                .collect();
            Ok(Reply {
                issue: None,
                text: json!({"items": rows}).to_string(),
                input: 1,
                output: 1,
            })
        }
    };
    let mut first_checkpoint = crate::ai::checkpoint::Checkpoint::prepare_new_at(
        Some(checkpoint_path.clone()),
        &root,
        &config,
        std::slice::from_ref(&old_entry),
        false,
    );
    let first_skip = first_checkpoint.skip_requests(Reuse::ForceRefresh, RunMode::New);
    let mut first_events = Vec::new();
    let info = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut first_checkpoint,
        std::slice::from_ref(&old_entry),
        Some(cache_old.clone()),
        Reuse::ForceRefresh,
        &first_skip,
        reply("旧安装包判定"),
        |event| first_events.push(event),
    );
    assert_eq!(info.identified, 1);
    assert!(first_events.iter().any(|event| matches!(
        event,
        Event::Identified {
            cached: false,
            decision,
            ..
        } if decision.purpose == "旧安装包判定"
    )));
    let old_checkpoint_bytes = fs::read(&checkpoint_path).unwrap();
    let old_cache_bytes = fs::read(&cache_old).unwrap();
    let checkpoint_new = base.join("checkpoint-new.json");
    let checkpoint_continue = base.join("checkpoint-continue.json");
    fs::write(&checkpoint_new, &old_checkpoint_bytes).unwrap();
    fs::write(&checkpoint_continue, &old_checkpoint_bytes).unwrap();
    let cache_new = base.join("cache-new.json");
    let cache_continue = base.join("cache-continue.json");
    fs::write(&cache_new, &old_cache_bytes).unwrap();
    fs::write(&cache_continue, &old_cache_bytes).unwrap();

    // Change the modified time without changing the exact size.
    let writer = fs::OpenOptions::new().write(true).open(&file).unwrap();
    writer
        .set_modified(old_modified + Duration::from_secs(60))
        .unwrap();
    drop(writer);
    let new_entry = entry_for(&file);
    assert_eq!(new_entry.size, old_entry.size);
    assert_ne!(new_entry.modified, old_entry.modified);

    // RunMode::New with Reuse::Allowed and an old checkpoint: the changed
    // file must reset to NotStarted and must not be suppressed by the old
    // checkpoint skip set.
    let mut fresh = crate::ai::checkpoint::Checkpoint::prepare_new_at(
        Some(checkpoint_new),
        &root,
        &config,
        std::slice::from_ref(&new_entry),
        true,
    );
    let new_skip = fresh.skip_requests(Reuse::Allowed, RunMode::New);
    assert!(!new_skip.contains(&file));
    let requested = Arc::new(Mutex::new(Vec::new()));
    let request_seen = requested.clone();
    let mut new_events = Vec::new();
    let info = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut fresh,
        std::slice::from_ref(&new_entry),
        Some(cache_new),
        Reuse::Allowed,
        &new_skip,
        move |batch| {
            let mut seen = request_seen.lock().unwrap();
            seen.extend(batch.iter().map(|row| row.item.path.clone()));
            drop(seen);
            reply("新安装包判定")(batch)
        },
        |event| new_events.push(event),
    );
    assert_eq!(info.identified, 1);
    assert_eq!(
        requested.lock().unwrap().as_slice(),
        [file.clone()].as_slice()
    );
    assert!(new_events.iter().any(|event| matches!(
        event,
        Event::Identified {
            cached: false,
            decision,
            ..
        } if decision.purpose == "新安装包判定"
    )));

    // RunMode::Continue with the old checkpoint: refresh_live resets the
    // changed file before skip_requests; old cache cannot replay.
    let mut continued =
        crate::ai::checkpoint::Checkpoint::load_at(&checkpoint_continue, &root, &config).unwrap();
    continued.refresh_live();
    assert!(continued.candidates.values().any(|candidate| {
        candidate.entry.path == file
            && matches!(candidate.state, crate::ai::checkpoint::State::NotStarted)
    }));
    let continue_skip = continued.skip_requests(Reuse::Allowed, RunMode::Continue);
    assert!(!continue_skip.contains(&file));
    let requested = Arc::new(Mutex::new(Vec::new()));
    let request_seen = requested.clone();
    let mut continue_events = Vec::new();
    let info = execute_checkpointed(
        &config,
        &keep,
        &stop,
        Some(&scope),
        &mut continued,
        std::slice::from_ref(&new_entry),
        Some(cache_continue),
        Reuse::Allowed,
        &continue_skip,
        move |batch| {
            let mut seen = request_seen.lock().unwrap();
            seen.extend(batch.iter().map(|row| row.item.path.clone()));
            drop(seen);
            reply("续跑新判定")(batch)
        },
        |event| continue_events.push(event),
    );
    assert_eq!(info.identified, 1);
    assert_eq!(
        requested.lock().unwrap().as_slice(),
        [file.clone()].as_slice()
    );
    assert!(continue_events.iter().any(|event| matches!(
        event,
        Event::Identified {
            cached: false,
            decision,
            ..
        } if decision.purpose == "续跑新判定"
    )));
    let _ = fs::remove_dir_all(&base);
}
