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
    for id in 1..=4 {
        assert_eq!(answers[&id].advice, None);
    }
    assert_eq!(answers[&2].kind, None);
    assert!(answers[&2].reason.is_empty());
    assert!(answers[&3].risk.is_empty());
    assert_eq!(answers[&5].advice, Some(Advice::Review));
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
        filtered: true,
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
        filtered: false,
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
            Event::NotStarted { count } => counts.3 += count,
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
        filtered: false,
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
        filtered: true,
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
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[&items[3].path], decisions[&items[3].path]);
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
        filtered: false,
        excluded: Vec::new(),
    };
    let plan = job::Plan {
        config: &Config::default(),
        keep: &KeepList::default(),
        stop: &AtomicBool::new(false),
        scope: Some(&scope),
    };
    for (all_empty, expected) in [(false, (52, 12, 0, 60)), (true, (0, 48, 16, 40))] {
        let mut counts = (0, 0, 0, 0);
        plan.execute(
            &items,
            |e| match e {
                Event::Identified { .. } => counts.0 += 1,
                Event::Failed { count, .. } => counts.1 += count,
                Event::NotStarted { count } => counts.2 += count,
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
        filtered: false,
        excluded: vec![],
    };
    let keep = KeepList::default();
    let stop = AtomicBool::new(false);
    let config = Config::default();
    let targets = evidence::candidates(&scope, &[], &keep, &stop);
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
                if scope.filtered {
                    assert_eq!(rows.len(),1);
                } else {
                    assert_eq!(rows.len(),2);
                    assert_eq!(rows[1].item.path,dirs[3]);
                }
                json!([{"id":2,"purpose":"本地权重分片","kind":"dev"},{"id":1,"purpose":"Ollama 模型库","kind":"dev"}])
            };
            Ok(Reply{issue:None,text:reply.to_string(),input:30,output:10})
        });
        assert_eq!(found[&dirs[2]], "Ollama 模型库");
        if scope.filtered {
            assert_eq!(found.len(), 1);
        } else {
            assert_eq!(found[&dirs[3]], "本地权重分片");
        }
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
    scope.filtered = true;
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
