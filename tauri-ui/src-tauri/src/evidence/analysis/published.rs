//! Only a committed, revalidated ledger version can produce cards.
use super::*;
use dashao_huo::model::Advice;
use std::collections::HashSet;
use wire::Level;

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Summary {
    suggested: usize,
    review: usize,
    protected: usize,
    insufficient: usize,
    selected: usize,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Receipt {
    pub publication_id: String,
    pub published_at: u64,
    pub summary: Summary,
    pub scope_total: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Recovery {
    checked: usize,
    failed: usize,
    not_started: usize,
    checking: usize,
    refresh: bool,
}

pub(super) fn levels(d: &Draft, p: &Prepared) -> Vec<Option<Level>> {
    let mut protected = HashSet::new();
    for (r, c) in d.rows.iter().zip(&p.items) {
        if matches!(
            r.status,
            Status::Done {
                answer: Answer::Decision {
                    advice: Level::Protected,
                    ..
                } | Answer::Insufficient { .. },
                ..
            }
        ) {
            protected.extend(c.entry.path.ancestors().skip(1));
        }
    }
    d.rows
        .iter()
        .zip(&p.items)
        .map(|(r, c)| {
            let Status::Done {
                answer: Answer::Decision { advice, .. },
                ..
            } = &r.status
            else {
                return None;
            };
            let local = match c.entry.advice {
                Advice::Clean | Advice::Suggested => Level::Suggested,
                Advice::Review => Level::Review,
                Advice::Protected => Level::Protected,
            };
            let blocked = protected.contains(c.entry.path.as_path())
                || p.snapshot.blocks_subtree(&c.entry.path);
            Some(if blocked {
                Level::Protected
            } else {
                local.max(*advice)
            })
        })
        .collect()
}
// The final verdict can come from the local advice floor or subtree protection.
// The explanation and refs still belong to the answer; cache hits stay explicit.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Source {
    Ai,
    Cache,
    Local,
}
fn origin(row: &Row, level: Option<Level>) -> Source {
    match &row.status {
        Status::Done { cached: true, .. } => Source::Cache,
        Status::Done {
            answer: Answer::Decision { advice, .. },
            ..
        } if level > Some(*advice) => Source::Local,
        _ => Source::Ai,
    }
}
pub(super) fn stamp_sources(d: &mut Draft, p: &Prepared) {
    let verdicts = levels(d, p);
    for (row, level) in d.rows.iter_mut().zip(verdicts) {
        row.source = Some(origin(row, level));
    }
}
pub(super) fn receipt(d: &Draft, p: &Prepared, published_at: u64) -> Receipt {
    let mut summary = Summary::default();
    for level in levels(d, p) {
        match level {
            None => summary.insufficient += 1,
            Some(Level::Suggested) => summary.suggested += 1,
            Some(Level::Review) => summary.review += 1,
            Some(Level::Protected) => summary.protected += 1,
        }
    }
    Receipt {
        publication_id: d.job_id.clone(),
        published_at,
        summary,
        scope_total: d.rows.len(),
    }
}

pub(crate) fn history(
    root: &Path,
    p: &Prepared,
    cfg: &AiConfig,
) -> (Option<Recovery>, Vec<Receipt>) {
    let dir = directory(root);
    let Ok(b) = Binding::new(p, cfg) else {
        return Default::default();
    };
    let Ok(ledger) = Ledger::read(&dir, &b.scope) else {
        return Default::default();
    };
    let recovery = checkpoint(&dir, &b)
        .filter(|d| !ledger.contains(&d.job_id) && d.valid(p, &b, cfg))
        .map(|mut d| {
            interrupted(&mut d);
            let stats = Progress::from_draft(&d);
            Recovery {
                checked: stats.checked,
                failed: stats.failed,
                not_started: stats.not_started,
                checking: stats.checking,
                refresh: d.refresh,
            }
        });
    let versions = ledger
        .versions
        .iter()
        .filter(|v| v.data.complete() && v.data.valid(p, &b, cfg))
        .map(|v| receipt(&v.data, p, v.published_at))
        .collect();
    (recovery, versions)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SuggestionView {
    object_id: String,
    bucket: &'static str,
    display_name: String,
    display_path: PathBuf,
    bytes: u64,
    source: Source,
    local_override: bool,
    evidence_refs: Vec<String>,
    refined: bool,
    purpose: String,
    facts: Vec<String>,
    reason: String,
    impact: String,
    verdict: Level,
    allowed_actions: Vec<&'static str>,
    selected: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    items: Vec<SuggestionView>,
    next_cursor: Option<String>,
}

// Shared publication barrier: never accept a path, evidence or permissions from IPC.
pub(super) struct Publication {
    pub p: Prepared,
    pub d: Draft,
    pub cfg: AiConfig,
    pub latest: bool,
}
pub(super) fn load(root: &Path, scan: Arc<ScanSnapshot>, id: &str) -> Result<Publication, String> {
    let cfg = ai_config::read_for_prepare(root)?;
    let invalid = "当前扫描、配置或目录已变化，请重新确认";
    if !scan.current() {
        return Err(invalid.into());
    }
    let ctx = Context::new(&scan, &cfg.api_key).ok_or(invalid)?;
    let (items, _) = ctx.candidates()?;
    let p = Prepared {
        ticket: String::new(),
        issued: std::time::Instant::now(),
        snapshot: scan.clone(),
        policy: "EvidencePolicy/v1",
        config_digest: [0; 32],
        items,
    };
    let b = Binding::new(&p, &cfg)?;
    let ledger = Ledger::read(&directory(root), &b.scope)?;
    let latest = ledger.versions.first().is_some_and(|v| v.data.job_id == id);
    let d = ledger
        .versions
        .into_iter()
        .find(|v| v.data.job_id == id && v.data.complete())
        .ok_or("没有对应的已发布版本")?
        .data;
    if !d.valid(&p, &b, &cfg) {
        return Err(invalid.into());
    }
    if !scan.current() || cfg != ai_config::read_for_prepare(root)? {
        return Err(STALE.into());
    }
    Ok(Publication { p, d, cfg, latest })
}

pub(super) fn items(
    root: &Path,
    scan: Arc<ScanSnapshot>,
    id: &str,
    bucket: Option<String>,
    cursor: Option<String>,
) -> Result<Page, String> {
    let Publication { p, d, cfg, latest } = load(root, scan.clone(), id)?;
    let invalid = STALE;
    let ctx = Context::new(&scan, &cfg.api_key).ok_or(invalid)?;
    let bucket = bucket.as_deref().unwrap_or("all");
    if bucket != "all" && !Bucket::ALL.iter().any(|b| b.id() == bucket) {
        return Err("未知分类".into());
    }
    let start = if let Some(c) = cursor {
        let (prefix, n) = c.rsplit_once(':').ok_or("分页标识无效")?;
        let n = n.parse::<usize>().map_err(|_| "分页标识无效")?;
        if prefix != format!("{id}:{bucket}") || n >= p.items.len() {
            return Err("分页版本或分类不匹配".into());
        }
        n
    } else {
        0
    };
    let mut page = Page {
        items: Vec::new(),
        next_cursor: None,
    };
    for (i, level) in levels(&d, &p).into_iter().enumerate().skip(start) {
        let c = &p.items[i];
        let r = &d.rows[i];
        if bucket != "all" && bucket != c.bucket.id() {
            continue;
        }
        let (
            Some(verdict),
            Status::Done {
                answer:
                    Answer::Decision {
                        purpose,
                        advice,
                        evidence_refs,
                        reason,
                        impact,
                        ..
                    },
                ..
            },
        ) = (level, &r.status)
        else {
            continue;
        };
        if page.items.len() == 40 {
            page.next_cursor = Some(format!("{id}:{bucket}:{i}"));
            break;
        }
        let mut actions = vec!["locate"];
        if latest {
            actions.push("keep");
        }
        if latest && verdict == Level::Suggested {
            actions.push("add")
        }
        let card = verified_card(c, &ctx, &r.key, r.deep.as_deref()).ok_or(invalid)?;
        page.items.push(SuggestionView {
            object_id: r.object_id.clone(),
            bucket: c.bucket.id(),
            display_name: c.entry.name.clone(),
            display_path: r.path.clone(),
            bytes: c.entry.size,
            // P2 records predate source but retain the exact answer and cached bit.
            source: r.source.unwrap_or_else(|| origin(r, Some(verdict))),
            local_override: verdict > *advice,
            evidence_refs: evidence_refs.clone(),
            refined: r.deep.is_some(),
            purpose: purpose.clone(),
            facts: card.facts(),
            reason: reason.clone(),
            impact: impact.clone(),
            verdict,
            allowed_actions: actions,
            selected: false,
        });
    }
    if !scan.current() || cfg != ai_config::read_for_prepare(root)? {
        return Err(invalid.into());
    }
    Ok(page)
}
