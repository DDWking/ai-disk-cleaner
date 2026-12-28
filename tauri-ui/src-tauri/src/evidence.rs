//! Confirmation binds local evidence to one scan and one provider configuration.
pub(crate) mod analysis;
mod card;
mod policy;

use crate::{
    ai_config,
    scan::{bucket_from_entry, stamp, Bucket, ScanManager, ScanSnapshot, Stamp},
};
use card::EvidenceCard;
use dashao_huo::{
    ai::{bridge, Scope},
    model::Entry,
    scan::Index,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
};
use tauri::{AppHandle, State};
use uuid::Uuid;

#[cfg(test)]
mod tests;

type Exclusions = BTreeMap<&'static str, usize>;
fn count(skips: &mut Exclusions, reason: &'static str) {
    *skips.entry(reason).or_default() += 1;
}

struct Context<'a> {
    scan: &'a ScanSnapshot,
    index: &'a Index,
    scope: Scope,
    names: bridge::Names,
}

impl<'a> Context<'a> {
    fn new(scan: &'a ScanSnapshot, key: &str) -> Option<Self> {
        if !scan.ready() {
            return None;
        }
        Some(Self {
            scan,
            index: scan.index.as_deref()?,
            scope: Scope {
                root: scan.root.clone(),
                index: scan.index.clone(),
                excluded: scan.protections.manual.clone(),
            },
            names: bridge::Names::new(key),
        })
    }
    fn stopped(&self) -> bool {
        self.scan.stop.load(Ordering::Acquire)
    }

    fn candidates(&self) -> Result<(Vec<Candidate>, Exclusions), String> {
        let (rows, mut exclusions) = self.select();
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            if self.stopped() {
                return Err("扫描已失效".into());
            }
            let path = &row.entry.path;
            let Some(identity) = stamp(path).filter(|s| s.volume == self.scan.identity.volume)
            else {
                count(&mut exclusions, "missingOrLink");
                continue;
            };
            let Some(mut card) = self.card(path) else {
                count(&mut exclusions, "noSafeEvidence");
                continue;
            };
            let Ok(modified) = std::fs::symlink_metadata(path).and_then(|m| m.modified()) else {
                count(&mut exclusions, "changed");
                continue;
            };
            if stamp(path) != Some(identity) {
                count(&mut exclusions, "changed");
                continue;
            }
            let evidence_hash =
                Sha256::digest(serde_json::to_vec(&card).map_err(|_| "无法核对证据")?).into();
            // Stable hash above uses a constant slot. Actual request IDs are reassigned per batch.
            card.id = items.len() as u32 + 1;
            items.push(Candidate {
                object_id: Uuid::new_v4(),
                parent_id: None,
                bucket: row.bucket,
                identity,
                modified,
                evidence_hash,
                card,
                local_hint: self.scan.has_hint(path),
                entry: row.entry,
            });
        }
        let ids: HashMap<_, _> = items
            .iter()
            .map(|c| (c.entry.path.clone(), c.object_id))
            .collect();
        for item in &mut items {
            item.parent_id = item
                .entry
                .path
                .ancestors()
                .skip(1)
                .find_map(|p| ids.get(p).copied());
        }
        Ok((items, exclusions))
    }
}

// No Serialize: object identity, evidence, classification and credentials never enter preview IPC.
struct Candidate {
    object_id: Uuid,
    parent_id: Option<Uuid>,
    bucket: Bucket,
    entry: Entry,
    identity: Stamp,
    modified: std::time::SystemTime,
    evidence_hash: [u8; 32],
    card: EvidenceCard,
    local_hint: bool,
}

pub(crate) struct Prepared {
    pub(crate) ticket: String,
    pub(crate) issued: std::time::Instant,
    pub(crate) snapshot: Arc<ScanSnapshot>,
    policy: &'static str,
    config_digest: [u8; 32],
    items: Vec<Candidate>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewScope {
    scan_id: u64,
    generation: u64,
    total: usize,
    by_bucket: BTreeMap<&'static str, usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanGaps {
    skipped: u64,
    incomplete: bool,
    truncated: bool,
    needs_index: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    scope: PreviewScope,
    provider: String,
    model: String,
    endpoint: String,
    configured: bool,
    evidence_ready: bool,
    evidence_types: &'static [&'static str],
    billing_notice: &'static str,
    scan_gaps: ScanGaps,
    exclusions: Exclusions,
    pub(crate) ticket: Option<String>,
    recovery: Option<analysis::Recovery>,
    publications: Vec<analysis::Receipt>,
    refresh_billing_notice: &'static str,
}

pub(crate) fn prepare(manager: &ScanManager, scan_id: u64, dir: &Path) -> Result<Preview, String> {
    let (scan, revision) = manager.begin_preview(scan_id)?;
    let validate = || {
        if !scan.current() {
            manager.invalidate_scan(scan_id);
            return Err("扫描根或保护范围已变化，请重新扫描".to_owned());
        }
        Ok(())
    };
    validate()?;
    let cfg = ai_config::read_for_prepare(dir)?;
    let endpoint =
        ai_config::resolve_chat_completions_url(&cfg.provider, &cfg.base_url)?.to_string();
    if !cfg.api_key.is_empty()
        && (cfg.model.contains(&cfg.api_key) || endpoint.contains(&cfg.api_key))
    {
        return Err("请勿在模型名称或接口地址中填写密钥".into());
    }
    let (items, exclusions) = match Context::new(&scan, &cfg.api_key) {
        Some(ctx) => ctx.candidates()?,
        None => (Vec::new(), Exclusions::new()),
    };
    validate()?;
    if ai_config::read_for_prepare(dir)? != cfg {
        return Err("配置已变化，请重新确认".into());
    }
    let mut by_bucket = Bucket::ALL
        .into_iter()
        .map(|b| (b.id(), 0))
        .collect::<BTreeMap<_, _>>();
    for item in &items {
        *by_bucket.entry(item.bucket.id()).or_default() += 1;
    }
    let scope = PreviewScope {
        scan_id: scan.scan_id,
        generation: scan.generation,
        total: items.len(),
        by_bucket,
    };
    let configured = cfg.is_configured();
    let ready = scan.ready();
    let prepared = if configured && ready && !items.is_empty() {
        Some(Prepared {
            issued: std::time::Instant::now(),
            ticket: Uuid::new_v4().to_string(),
            snapshot: scan.clone(),
            policy: "EvidencePolicy/v1",
            config_digest: Sha256::digest(serde_json::to_vec(&cfg).map_err(|_| "无法核对配置")?)
                .into(),
            items,
        })
    } else {
        None
    };
    let ticket = prepared.as_ref().map(|p| p.ticket.clone());
    let (recovery, publications) = prepared
        .as_ref()
        .map(|p| analysis::history(dir, p, &cfg))
        .unwrap_or_default();
    validate()?;
    manager.finish_preview(&scan, revision, prepared)?;
    Ok(Preview {
        scope,
        recovery,
        publications,
        refresh_billing_notice: "重新识别会跳过响应缓存，重新请求全部目录并产生费用。",
        provider: cfg.provider,
        model: cfg.model,
        endpoint,
        configured,
        evidence_ready: ready,
        evidence_types: &[
            "请求内编号",
            "过滤后目录名",
            "固定环境标签",
            "最多 5 个过滤后子目录名",
            "固定标记",
            "本层类型计数",
            "许可类型统计",
            "子层特征",
        ],
        billing_notice: "确认后可能分多次请求并计费，本次预览不发送请求。",
        scan_gaps: ScanGaps {
            skipped: scan.skipped,
            incomplete: scan.incomplete,
            truncated: scan.truncated,
            needs_index: !ready,
        },
        exclusions,
        ticket,
    })
}

#[tauri::command]
pub(crate) async fn ai_prepare(
    app: AppHandle,
    manager: State<'_, ScanManager>,
    scan_id: u64,
) -> Result<Preview, String> {
    let dir = ai_config::config_dir(&app)?;
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || prepare(&manager, scan_id, &dir))
        .await
        .map_err(|_| "准备扫描证据失败，请重试".to_owned())?
}
