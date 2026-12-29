//! Only a committed, revalidated ledger version can produce cards.
use super::*;
use dashao_huo::model::Advice;
use std::collections::{BTreeMap, HashMap, HashSet};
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
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BucketDot {
    verdict: &'static str,
    share_bytes: u64,
    count: usize,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AttributionStatus {
    Trusted,
    #[default]
    Unattributed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttributionReason {
    MissingShare,
    InvalidShare,
    ZeroShare,
    NoCards,
    Overflow,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BucketAttribution {
    pub status: AttributionStatus,
    pub reason: Option<AttributionReason>,
    pub bucket_bytes: u64,
    pub share_sum_bytes: Option<u64>,
    pub residual_bytes: Option<u64>,
    pub card_count: usize,
}
#[derive(Clone, Debug)]
pub(super) struct AttributionProjection {
    pub buckets: [BucketAttribution; 5],
    pub item_shares: Vec<Option<u64>>,
}
#[derive(Clone, Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BucketOverview {
    suggested: usize,
    review: usize,
    protected: usize,
    insufficient: usize,
    protected_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    bucket_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    share_sum_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    residual_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attribution_status: Option<AttributionStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attribution_reason: Option<AttributionReason>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    dots: Vec<BucketDot>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Receipt {
    pub publication_id: String,
    pub published_at: u64,
    pub summary: Summary,
    pub scope_total: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub bucket_overview: BTreeMap<&'static str, BucketOverview>,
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
// A scan owns this projection. Job generations advance independently of scan generations.
#[derive(Default)]
pub(crate) struct DetailCards {
    scan_id: u64,
    generation: u64,
    rows: HashMap<PathBuf, Option<DetailCard>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DetailCard {
    pub publication_id: String,
    pub object_id: String,
    verdict: Level,
    reason: String,
    impact: String,
    #[serde(skip)]
    identity: crate::scan::Stamp,
    #[serde(skip)]
    modified: std::time::SystemTime,
}

impl DetailCards {
    pub(super) fn from_decisions(d: &Draft, p: &Prepared) -> Self {
        let mut cards = Self {
            scan_id: p.snapshot.scan_id,
            generation: p.snapshot.generation,
            rows: HashMap::new(),
        };
        for ((row, candidate), level) in d.rows.iter().zip(&p.items).zip(levels(d, p)) {
            let (Some(verdict), Status::Done { answer: Answer::Decision { reason, impact, .. }, .. }) =
                (level, &row.status) else { continue };
            let Ok(relative) = row.path.strip_prefix(&p.snapshot.root) else { continue };
            if relative.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                continue;
            }
            // Ambiguous normalized paths are not eligible for a match.
            cards.rows.entry(normalized_path(relative)).and_modify(|v| *v = None)
                .or_insert_with(|| Some(DetailCard {
                    publication_id: d.job_id.clone(), object_id: row.object_id.clone(), verdict,
                    reason: reason.clone(), impact: impact.clone(),
                    identity: candidate.identity, modified: candidate.modified,
                }));
        }
        cards
    }

    pub(crate) fn find(&self, scan_id: u64, generation: u64, relative: &Path,
        identity: crate::scan::Stamp, modified: std::time::SystemTime) -> Option<DetailCard> {
        if (scan_id, generation) != (self.scan_id, self.generation) { return None; }
        let card = self.rows.get(&normalized_path(relative))?.as_ref()?;
        (card.identity == identity && card.modified == modified).then(|| card.clone())
    }
}

fn normalized_path(path: &Path) -> PathBuf {
    let clean: PathBuf = path.components().collect();
    #[cfg(windows)]
    {
        PathBuf::from(clean.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        clean
    }
}

/// Authoritative read-only share & attribution projection (E1):
/// - Evaluates the full published version once per bucket so page 1 and later
///   pages share the exact same bucket-level `AttributionStatus` & `reason`.
/// - Deducts sizes of direct card-producing descendants in the same bucket via
///   exact normalized `Path` component ancestry (never display name or string prefix).
/// - Marks a bucket `Trusted` iff it has >=1 card, every card has a unique
///   non-empty `object_id`, non-empty matching path, no duplicate path or
///   cross-bucket/child>parent contradiction, and `0 < sum(share) <= T`, emitting
///   exact `residual_bytes = T - sum(share)`. Any anomaly degrades the entire
///   bucket to `Unattributed` with `share_bytes = None` (zero raw-bytes fallback).
pub(super) fn project_attribution(
    d: &Draft,
    p: &Prepared,
    verdicts: &[Option<Level>],
) -> AttributionProjection {
    let bucket_totals = p.snapshot.bucket_totals;
    let mut buckets = [BucketAttribution {
        status: AttributionStatus::Unattributed,
        reason: None,
        bucket_bytes: 0,
        share_sum_bytes: None,
        residual_bytes: None,
        card_count: 0,
    }; 5];
    for b in 0..5 {
        buckets[b].bucket_bytes = bucket_totals[b];
    }

    let n = p.items.len();
    let mut item_shares = vec![None; n];
    if d.rows.len() != n || verdicts.len() != n {
        for b in 0..5 {
            buckets[b].reason = Some(AttributionReason::MissingShare);
        }
        return AttributionProjection {
            buckets,
            item_shares,
        };
    }

    let mut is_card = vec![false; n];
    let mut card_count = [0usize; 5];
    let mut bucket_error: [Option<AttributionReason>; 5] = [None; 5];
    let mut seen_ids: HashMap<&str, usize> = HashMap::new();
    let mut by_path: HashMap<PathBuf, (usize, usize)> = HashMap::new();
    let mut norm_paths: Vec<Option<PathBuf>> = vec![None; n];

    let mark_error = |errors: &mut [Option<AttributionReason>; 5],
                      b: usize,
                      reason: AttributionReason| {
        if errors[b].is_none() {
            errors[b] = Some(reason);
        }
    };

    for i in 0..n {
        let decision = verdicts[i].is_some()
            && matches!(
                &d.rows[i].status,
                Status::Done {
                    answer: Answer::Decision { .. },
                    ..
                }
            );
        if !decision {
            continue;
        }
        is_card[i] = true;
        let b = p.items[i].bucket.index();
        card_count[b] += 1;

        let obj_id = d.rows[i].object_id.as_str();
        let entry_norm = normalized_path(&p.items[i].entry.path);
        let row_norm = normalized_path(&d.rows[i].path);

        if obj_id.is_empty() || entry_norm.as_os_str().is_empty() || row_norm.as_os_str().is_empty()
        {
            mark_error(&mut bucket_error, b, AttributionReason::MissingShare);
            continue;
        }
        if entry_norm != row_norm {
            mark_error(&mut bucket_error, b, AttributionReason::InvalidShare);
        }
        if let Some(&prev_b) = seen_ids.get(obj_id) {
            mark_error(&mut bucket_error, prev_b, AttributionReason::InvalidShare);
            mark_error(&mut bucket_error, b, AttributionReason::InvalidShare);
        } else {
            seen_ids.insert(obj_id, b);
        }
        if let Some(&(_, prev_b)) = by_path.get(&entry_norm) {
            mark_error(&mut bucket_error, prev_b, AttributionReason::InvalidShare);
            mark_error(&mut bucket_error, b, AttributionReason::InvalidShare);
        } else {
            by_path.insert(entry_norm.clone(), (i, b));
        }
        norm_paths[i] = Some(entry_norm);
    }

    let mut child_sum = vec![0u64; n];
    for i in 0..n {
        if !is_card[i] {
            continue;
        }
        let b = p.items[i].bucket.index();
        let Some(ref path) = norm_paths[i] else {
            continue;
        };
        if let Some((parent_idx, parent_b)) = path
            .ancestors()
            .skip(1)
            .find_map(|anc| by_path.get(anc).copied())
        {
            if parent_b != b {
                mark_error(&mut bucket_error, parent_b, AttributionReason::InvalidShare);
                mark_error(&mut bucket_error, b, AttributionReason::InvalidShare);
            } else {
                match child_sum[parent_idx].checked_add(p.items[i].entry.size) {
                    Some(sum) => child_sum[parent_idx] = sum,
                    None => mark_error(&mut bucket_error, b, AttributionReason::InvalidShare),
                }
            }
        }
    }

    let mut bucket_share_sums = [0u64; 5];
    let mut raw_shares = vec![0u64; n];
    for i in 0..n {
        if !is_card[i] {
            continue;
        }
        let b = p.items[i].bucket.index();
        if bucket_error[b].is_some() {
            continue;
        }
        let own_size = p.items[i].entry.size;
        if child_sum[i] > own_size {
            mark_error(&mut bucket_error, b, AttributionReason::InvalidShare);
            continue;
        }
        let w = own_size - child_sum[i];
        raw_shares[i] = w;
        match bucket_share_sums[b].checked_add(w) {
            Some(sum) => bucket_share_sums[b] = sum,
            None => mark_error(&mut bucket_error, b, AttributionReason::Overflow),
        }
    }

    for b in 0..5 {
        let t = bucket_totals[b];
        buckets[b].bucket_bytes = t;
        buckets[b].card_count = card_count[b];
        if card_count[b] == 0 {
            buckets[b].status = AttributionStatus::Unattributed;
            buckets[b].reason = Some(AttributionReason::NoCards);
        } else if let Some(err) = bucket_error[b] {
            buckets[b].status = AttributionStatus::Unattributed;
            buckets[b].reason = Some(err);
        } else if bucket_share_sums[b] > t {
            buckets[b].status = AttributionStatus::Unattributed;
            buckets[b].reason = Some(AttributionReason::Overflow);
        } else if bucket_share_sums[b] == 0 {
            buckets[b].status = AttributionStatus::Unattributed;
            buckets[b].reason = Some(AttributionReason::ZeroShare);
        } else {
            let w = bucket_share_sums[b];
            buckets[b].status = AttributionStatus::Trusted;
            buckets[b].reason = None;
            buckets[b].share_sum_bytes = Some(w);
            buckets[b].residual_bytes = Some(t - w);
        }
    }

    for i in 0..n {
        if is_card[i] && buckets[p.items[i].bucket.index()].status == AttributionStatus::Trusted {
            item_shares[i] = Some(raw_shares[i]);
        }
    }

    AttributionProjection {
        buckets,
        item_shares,
    }
}

fn build_bucket_overview(
    d: &Draft,
    p: &Prepared,
    verdicts: &[Option<Level>],
    proj: &AttributionProjection,
) -> BTreeMap<&'static str, BucketOverview> {
    let mut raw_dots: [Vec<(&'static str, u64)>; 5] = Default::default();
    let mut stats: [BucketOverview; 5] = Default::default();

    for (i, &level) in verdicts.iter().enumerate() {
        let Some(c) = p.items.get(i) else {
            continue;
        };
        let b = c.bucket.index();
        let entry = &mut stats[b];
        // Never fall back to raw `c.entry.size` when a bucket is unattributed.
        let weight = proj.item_shares.get(i).and_then(|s| *s).unwrap_or(0);
        let is_decision = d.rows.get(i).is_some_and(|r| {
            matches!(
                r.status,
                Status::Done {
                    answer: Answer::Decision { .. },
                    ..
                }
            )
        });
        match level {
            None => entry.insufficient += 1,
            Some(Level::Suggested) => {
                entry.suggested += 1;
                if is_decision {
                    raw_dots[b].push(("suggested", weight));
                }
            }
            Some(Level::Review) => {
                entry.review += 1;
                if is_decision {
                    raw_dots[b].push(("review", weight));
                }
            }
            Some(Level::Protected) => {
                entry.protected += 1;
                if is_decision {
                    entry.protected_bytes = entry.protected_bytes.saturating_add(weight);
                }
            }
        }
    }

    let mut out = BTreeMap::new();
    for bucket in Bucket::ALL {
        let b = bucket.index();
        let attr = proj.buckets[b];
        let ov = &mut stats[b];
        let total_items = ov.suggested + ov.review + ov.protected + ov.insufficient;
        if total_items == 0 && attr.bucket_bytes == 0 {
            continue;
        }
        ov.bucket_bytes = Some(attr.bucket_bytes);
        ov.share_sum_bytes = attr.share_sum_bytes;
        ov.residual_bytes = attr.residual_bytes;
        ov.attribution_status = Some(attr.status);
        ov.attribution_reason = attr.reason;
        if attr.status == AttributionStatus::Trusted {
            ov.protected_bytes = ov.protected_bytes.min(attr.bucket_bytes);
        } else {
            ov.protected_bytes = 0;
        }
        let items = &raw_dots[b];
        if items.len() <= 5 {
            ov.dots = items
                .iter()
                .map(|&(verdict, share_bytes)| BucketDot {
                    verdict,
                    share_bytes,
                    count: 1,
                })
                .collect();
        } else {
            let cap = 5usize;
            for j in 0..cap {
                let s0 = j * items.len() / cap;
                let s1 = (j + 1) * items.len() / cap;
                if s1 <= s0 {
                    continue;
                }
                let slice = &items[s0..s1];
                let first = slice[0].0;
                let verdict = if slice.iter().all(|x| x.0 == first) {
                    first
                } else {
                    "mixed"
                };
                let share_bytes = slice
                    .iter()
                    .fold(0u64, |acc, x| acc.saturating_add(x.1));
                ov.dots.push(BucketDot {
                    verdict,
                    share_bytes,
                    count: slice.len(),
                });
            }
        }
        out.insert(bucket.id(), ov.clone());
    }
    out
}

pub(super) fn receipt(d: &Draft, p: &Prepared, published_at: u64) -> Receipt {
    let verdicts = levels(d, p);
    let proj = project_attribution(d, p, &verdicts);
    let mut summary = Summary::default();
    for &level in &verdicts {
        match level {
            None => summary.insufficient += 1,
            Some(Level::Suggested) => summary.suggested += 1,
            Some(Level::Review) => summary.review += 1,
            Some(Level::Protected) => summary.protected += 1,
        }
    }
    let bucket_overview = build_bucket_overview(d, p, &verdicts, &proj);
    Receipt {
        publication_id: d.job_id.clone(),
        published_at,
        summary,
        scope_total: d.rows.len(),
        bucket_overview,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    share_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attribution_status: Option<AttributionStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attribution_reason: Option<AttributionReason>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    attribution_status: Option<AttributionStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attribution_reason: Option<AttributionReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bucket_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    share_sum_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    residual_bytes: Option<u64>,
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

pub(super) fn page_from_publication(
    pub_data: &Publication,
    ctx: &Context<'_>,
    id: &str,
    bucket: &str,
    cursor: Option<String>,
) -> Result<Page, String> {
    let Publication { p, d, latest, .. } = pub_data;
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
    let verdicts = levels(d, p);
    let proj = project_attribution(d, p, &verdicts);
    let bucket_attr = Bucket::ALL
        .iter()
        .copied()
        .find(|b| b.id() == bucket)
        .map(|b| proj.buckets[b.index()]);
    let mut page = Page {
        items: Vec::new(),
        next_cursor: None,
        attribution_status: bucket_attr.map(|a| a.status),
        attribution_reason: bucket_attr.and_then(|a| a.reason),
        bucket_bytes: bucket_attr.map(|a| a.bucket_bytes),
        share_sum_bytes: bucket_attr.and_then(|a| a.share_sum_bytes),
        residual_bytes: bucket_attr.and_then(|a| a.residual_bytes),
    };
    for (i, level) in verdicts.into_iter().enumerate().skip(start) {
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
        if *latest {
            actions.push("keep");
        }
        if *latest && verdict == Level::Suggested {
            actions.push("add")
        }
        let card = verified_card(c, ctx, &r.key, r.deep.as_deref()).ok_or(STALE)?;
        let item_attr = proj.buckets[c.bucket.index()];
        page.items.push(SuggestionView {
            object_id: r.object_id.clone(),
            bucket: c.bucket.id(),
            display_name: c.entry.name.clone(),
            display_path: r.path.clone(),
            bytes: c.entry.size,
            share_bytes: proj.item_shares[i],
            attribution_status: Some(item_attr.status),
            attribution_reason: item_attr.reason,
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
    Ok(page)
}

pub(super) fn items(
    root: &Path,
    scan: Arc<ScanSnapshot>,
    id: &str,
    bucket: Option<String>,
    cursor: Option<String>,
) -> Result<Page, String> {
    let pub_data = load(root, scan.clone(), id)?;
    let invalid = STALE;
    let ctx = Context::new(&scan, &pub_data.cfg.api_key).ok_or(invalid)?;
    let bucket = bucket.as_deref().unwrap_or("all");
    let page = page_from_publication(&pub_data, &ctx, id, bucket, cursor)?;
    if !scan.current() || pub_data.cfg != ai_config::read_for_prepare(root)? {
        return Err(invalid.into());
    }
    Ok(page)
}
