//! Optional offline guide check. Input is a synthetic multi-page publication,
//! not a filesystem root. Output is the visit trace from the production queue.
use dashao_huo::{
    ai::Decision,
    model::{self, Advice, Entry, Kind},
    page::{self, Page},
    scan::Update,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
#[allow(dead_code)]
#[path = "../src/proactive.rs"]
mod proactive;
fn tier(s: &str) -> Advice {
    match s {
        "clean" => Advice::Clean,
        "suggested" => Advice::Suggested,
        "protected" => Advice::Protected,
        _ => Advice::Review,
    }
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    let input = args.next().expect("fixture");
    let output = args.next().expect("new output path");
    let data: Value = serde_json::from_slice(&std::fs::read(input).unwrap()).unwrap();
    let objects = data["objects"].as_array().unwrap();
    let mut pages = vec![];
    for id in ["P1", "P2", "P3", "P4"] {
        let src: Vec<_> = objects.iter().filter(|v| v["page_id"] == id).collect();
        let mut p = Page::new(PathBuf::from(r"Q:\"));
        let mut pending = std::collections::HashSet::new();
        let rows: Vec<_> = src
            .iter()
            .map(|v| Entry {
                path: PathBuf::from(v["path"].as_str().unwrap()),
                name: v["name"].as_str().unwrap().into(),
                size: v["size"].as_u64().unwrap(),
                complete: v["complete"].as_bool().unwrap(),
                is_dir: v["is_dir"].as_bool().unwrap(),
                kind: Kind::Other,
                advice: tier(v["local_advice"].as_str().unwrap_or("review")),
                modified: None,
            })
            .collect();
        p.apply(Update::Listed(rows.clone()));
        p.apply(Update::Done);
        for (i, (e, v)) in rows.iter().zip(src).enumerate() {
            p.entries[i].advice = e.advice;
            let label = match e.path.to_string_lossy().as_ref() {
                s if s.contains("\\Downloads\\") => "安装包",
                s if s.contains("\\Series\\") => "剧集",
                s if s.contains("\\Project\\") => "工程资料",
                s if s.contains("\\Archive\\") => "归档",
                _ => &e.name,
            };
            match v["analysis_state"].as_str().unwrap() {
                "pending_failed" => {
                    pending.insert(e.path.clone());
                }
                "unpublished" => {}
                state => p.decided(
                    e.path.clone(),
                    Decision {
                        purpose: label.to_owned(),
                        advice: if state == "purpose_only" {
                            None
                        } else {
                            v["ai_advice"].as_str().map(tier)
                        },
                        reason: "fixture".into(),
                        impact: "check".into(),
                        ..Default::default()
                    },
                ),
            }
        }
        p.set_ai_pending(pending);
        p.finish_batch();
        pages.push(p);
    }
    let mut t = proactive::build_tour(
        Path::new(r"Q:\").into(),
        1,
        &pages.iter().collect::<Vec<_>>(),
    )
    .unwrap();
    let mut trace = vec![];
    let mut revisit = vec![];
    let mut previous = String::new();
    let mut steps = 0;
    while let Some(g) = t.current() {
        steps += 1;
        assert!(steps < 32);
        let id = match g.title.as_str() {
            "GPUCache" => "G-C1",
            "npm-cache" => "G-C2",
            "安装包" => "G-S1",
            "剧集" => "G-S2",
            "2024trip" => "G-R1",
            "工程资料" => "G-R2a",
            "归档" => "G-R2b",
            _ => panic!("unexpected {}", g.title),
        };
        if t.revisiting {
            revisit.push(id);
        } else {
            for e in &g.items {
                trace.push(json!({"path":e.path,"group_id":id,"advice":format!("{:?}",g.advice.unwrap_or(Advice::Review)).to_lowercase()}));
            }
            if matches!(id, "G-C2" | "G-R1") {
                let k = g.key.clone();
                t.choose(&k, proactive::Choice::Later);
            }
            if id == "G-R2b" {
                t.prev();
                previous = t.current().unwrap().title.clone();
                t.next();
            }
        }
        t.next();
    }
    println!(
        "groups={} paths={} previous={} revisit={:?}",
        t.groups.len(),
        trace.len(),
        previous,
        revisit
    );
    serde_json::to_writer_pretty(std::fs::File::create_new(output).unwrap(), &trace).unwrap();
    assert_eq!(previous, "工程资料");
    assert_eq!(revisit, ["G-C2", "G-R1"]);
}
