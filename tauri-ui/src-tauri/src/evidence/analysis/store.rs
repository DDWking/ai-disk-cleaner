//! Tauri-only, current-user sealed files. Never serialize a Prepared or AiConfig.
use super::*;
use ai_config::storage::crypt;
use serde::de::DeserializeOwned;
use std::{
    fs,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};

const MIB: usize = 1024 * 1024;
const CACHE_LIMIT: usize = 4 * MIB;
const DRAFT_LIMIT: usize = 8 * MIB;
const LEDGER_LIMIT: usize = 128 * MIB;
const CACHE: &[u8] = b"DashaoHuo.Tauri.Answers.v1";
const DRAFT: &[u8] = b"DashaoHuo.Tauri.Draft.v1";
const LEDGER: &[u8] = b"DashaoHuo.Tauri.Ledger.v1";
const STORAGE: &str = "本机记录写入或校验失败";

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub(super) fn digest(v: &impl Serialize) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).expect("serializable fingerprint"))
    )
}

// Intentionally exclude mutable UI save dates and request-local IDs. Paths
// must round-trip without lossy replacement on this filesystem.
pub(super) struct Binding {
    pub scope: String,
    pub keys: Vec<String>,
}
impl Binding {
    pub fn new(p: &Prepared, cfg: &AiConfig) -> Result<Self, String> {
        let s = &p.snapshot;
        let url = ai_config::resolve_chat_completions_url(&cfg.provider, &cfg.base_url)?;
        let protocol = digest(&(
            wire::SYSTEM,
            "chat/completions:v1",
            p.policy,
            &cfg.provider,
            &cfg.account_id,
            url.as_str(),
            &cfg.model,
            &cfg.api_key,
        ));
        let partition = digest(&(
            &protocol,
            &s.root,
            s.identity,
            s.protections.keep.paths(),
            &s.protections.manual,
        ));
        let mut keys = Vec::with_capacity(p.items.len());
        for c in &p.items {
            let path = c.entry.path.to_str().ok_or("无法核对目录编码")?;
            keys.push(digest(&(
                &partition,
                path,
                c.identity,
                c.modified,
                c.entry.modified,
                c.entry.size,
                c.bucket.id(),
                c.evidence_hash,
                format!("{:?}:{:?}", c.entry.kind, c.entry.advice),
                c.local_hint,
            )));
        }
        Ok(Self {
            scope: digest(&(&partition, &keys)),
            keys,
        })
    }
}
pub(super) fn deep_key(key: &str, card: &EvidenceCard) -> String {
    let mut normalized = card.clone();
    normalized.id = 1;
    digest(&(key, normalized))
}

fn read<T: DeserializeOwned>(
    path: &Path,
    domain: &[u8],
    limit: usize,
) -> Result<Option<T>, String> {
    let invalid = "无法核对当前用户的本机分析记录";
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(invalid.into()),
    };
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(invalid.into());
    }
    let bytes = fs::read(path).map_err(|_| invalid)?;
    let plain = crypt(&bytes, false, domain).ok_or(invalid)?;
    serde_json::from_slice(&plain)
        .map(Some)
        .map_err(|_| invalid.into())
}

pub(super) struct Staged {
    temp: PathBuf,
    path: PathBuf,
}
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temp);
    }
}
impl Staged {
    fn write(path: PathBuf, domain: &[u8], plain: &[u8], limit: usize) -> Result<Self, String> {
        if plain.len() > limit {
            return Err(STORAGE.into());
        }
        let cipher = crypt(plain, true, domain)
            .filter(|v| v.len() <= limit)
            .ok_or(STORAGE)?;
        let dir = path.parent().ok_or(STORAGE)?;
        fs::create_dir_all(dir).map_err(|_| STORAGE)?;
        let temp = dir.join(format!("{}.tmp", Uuid::new_v4()));
        let mut file = fs::File::create_new(&temp).map_err(|_| STORAGE)?;
        let staged = Self { temp, path };
        file.write_all(&cipher)
            .and_then(|_| file.sync_all())
            .map_err(|_| STORAGE)?;
        drop(file);
        let stored = fs::read(&staged.temp).map_err(|_| STORAGE)?;
        if crypt(&stored, false, domain).as_deref() != Some(plain) {
            return Err(STORAGE.into());
        }
        Ok(staged)
    }
    pub fn commit(self) -> Result<(), String> {
        fs::rename(&self.temp, &self.path).map_err(|_| STORAGE.into())
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Hit {
    key: String,
    at: u64,
    deep: Option<String>,
    answer: Answer,
}
#[derive(Default)]
pub(super) struct Cache {
    hits: HashMap<String, Hit>,
    dirty: bool,
}
impl Cache {
    pub fn load(dir: &Path) -> Self {
        let rows: Vec<Hit> = read(&dir.join("answers.bin"), CACHE, CACHE_LIMIT)
            .ok()
            .flatten()
            .unwrap_or_default();
        let time = now();
        let hits = rows
            .into_iter()
            .take(16_384)
            .filter(|r| r.at <= time && time - r.at < 30 * 86400)
            .map(|r| (r.key.clone(), r))
            .collect();
        Self { hits, dirty: false }
    }
    pub fn lookup(
        &self,
        key: &str,
        c: &Candidate,
        ctx: &Context<'_>,
        cfg: &AiConfig,
    ) -> Option<(Option<String>, Answer)> {
        let h = self.hits.get(key)?;
        let card = verified_card(c, ctx, key, h.deep.as_deref())?;
        h.answer
            .valid(&card, cfg, c)
            .then(|| (h.deep.clone(), h.answer.clone()))
    }
    pub fn insert(&mut self, row: &Row, answer: &Answer) {
        self.hits.insert(
            row.key.clone(),
            Hit {
                key: row.key.clone(),
                at: now(),
                deep: row.deep.clone(),
                answer: answer.clone(),
            },
        );
        self.dirty = true;
    }
    pub fn stage(&mut self, dir: &Path) -> Result<Option<Staged>, String> {
        if !self.dirty {
            return Ok(None);
        }
        let mut hits: Vec<_> = self.hits.values().collect();
        hits.sort_unstable_by_key(|h| std::cmp::Reverse(h.at));
        let mut buf = vec![b'['];
        for h in hits.iter().take(16_384) {
            let bytes = serde_json::to_vec(h).map_err(|_| STORAGE)?;
            if buf.len() + bytes.len() + 4096 > CACHE_LIMIT {
                break;
            }
            if buf.len() > 1 {
                buf.push(b',')
            }
            buf.extend_from_slice(&bytes);
        }
        buf.push(b']');
        let file = Staged::write(dir.join("answers.bin"), CACHE, &buf, CACHE_LIMIT)?;
        self.dirty = false;
        Ok(Some(file))
    }
}

pub(super) fn verified_card(
    c: &Candidate,
    ctx: &Context<'_>,
    key: &str,
    deep: Option<&str>,
) -> Option<EvidenceCard> {
    if let Some(expected) = deep {
        let card = ctx.deeper(c)?;
        (deep_key(key, &card) == expected).then_some(card)
    } else {
        Some(c.card.clone())
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub(super) enum Status {
    New,
    Failed(String),
    InFlight,
    Weak(Option<Answer>),
    PendingDeep,
    Done { answer: Answer, cached: bool },
}
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Row {
    pub path: PathBuf,
    pub object_id: String,
    pub key: String,
    pub deep: Option<String>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<published::Source>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abandon_reason: Option<String>,
}
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Draft {
    pub job_id: String,
    pub scan_id: u64,
    pub generation: u64,
    pub scope: String,
    pub refresh: bool,
    pub rows: Vec<Row>,
    pub usage: Usage,
    pub deep_parents: usize,
    pub deep_children: usize,
}
impl Draft {
    pub fn new(p: &Prepared, b: Binding, e: &Event, refresh: bool) -> Self {
        let rows = p
            .items
            .iter()
            .zip(b.keys)
            .map(|(c, key)| Row {
                key,
                path: c.entry.path.clone(),
                object_id: c.object_id.to_string(),
                deep: None,
                status: Status::New,
                source: None,
                abandon_reason: None,
            })
            .collect();
        Self {
            job_id: e.job_id.clone(),
            scan_id: e.scan_id,
            generation: e.generation,
            scope: b.scope,
            refresh,
            rows,
            usage: Usage::default(),
            deep_parents: 0,
            deep_children: 0,
        }
    }
    pub fn complete(&self) -> bool {
        !self.rows.is_empty()
            && self
                .rows
                .iter()
                .all(|r| matches!(r.status, Status::Done { .. }))
    }
    pub fn valid(&self, p: &Prepared, b: &Binding, cfg: &AiConfig) -> bool {
        if self.scope != b.scope
            || self.rows.len() != p.items.len()
            || self.rows.is_empty()
            || self.deep_parents > BATCH
            || self.deep_children > BATCH
        {
            return false;
        }
        let Some(ctx) = Context::new(&p.snapshot, &cfg.api_key) else {
            return false;
        };
        let mut seen = std::collections::HashSet::new();
        self.rows.iter().enumerate().all(|(i, r)| {
            let c = &p.items[i];
            if r.key != b.keys[i]
                || r.path != c.entry.path
                || !seen.insert(&r.object_id)
                || !current_item(c, &ctx)
            {
                return false;
            }
            let Some(card) = verified_card(c, &ctx, &r.key, r.deep.as_deref()) else {
                return false;
            };
            match &r.status {
                Status::Done { answer, .. } | Status::Weak(Some(answer)) => {
                    answer.valid(&card, cfg, c)
                }
                Status::PendingDeep => r.deep.is_some(),
                _ => true,
            }
        })
    }
}

pub(super) fn directory(root: &Path) -> PathBuf {
    root.join("analysis-v1")
}
pub(super) fn draft_path(dir: &Path, scope: &str) -> PathBuf {
    dir.join("checkpoints").join(format!("{scope}.bin"))
}
pub(super) fn ledger_path(dir: &Path, scope: &str) -> PathBuf {
    dir.join("published").join(format!("{scope}.bin"))
}
pub(super) fn save_checkpoint(dir: &Path, d: &Draft) -> Result<Staged, String> {
    if d.rows.len() > 20_000 {
        return Err(STORAGE.into());
    }
    Staged::write(
        draft_path(dir, &d.scope),
        DRAFT,
        &serde_json::to_vec(d).map_err(|_| STORAGE)?,
        DRAFT_LIMIT,
    )
}
pub(super) fn checkpoint(dir: &Path, b: &Binding) -> Option<Draft> {
    read::<Draft>(&draft_path(dir, &b.scope), DRAFT, DRAFT_LIMIT)
        .ok()
        .flatten()
        .filter(|d| d.rows.len() <= 20_000)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Version {
    pub published_at: u64,
    pub data: Draft,
}
#[derive(Serialize, Deserialize, Default)]
pub(super) struct Ledger {
    pub versions: Vec<Version>,
}
impl Ledger {
    pub fn read(dir: &Path, scope: &str) -> Result<Self, String> {
        Ok(read(&ledger_path(dir, scope), LEDGER, LEDGER_LIMIT)?.unwrap_or_default())
    }
    pub fn contains(&self, id: &str) -> bool {
        self.versions.iter().any(|v| v.data.job_id == id)
    }
    // A single atomic replace installs the entire manifest and all rows. The
    // first entry is current. Never load a corrupt previous ledger as empty.
    pub fn stage(mut self, dir: &Path, d: &Draft) -> Result<(Staged, u64), String> {
        if !d.complete() || self.contains(&d.job_id) {
            return Err(STORAGE.into());
        }
        let published_at = now();
        self.versions.insert(
            0,
            Version {
                published_at,
                data: d.clone(),
            },
        );
        self.versions.truncate(5);
        let file = Staged::write(
            ledger_path(dir, &d.scope),
            LEDGER,
            &serde_json::to_vec(&self).map_err(|_| STORAGE)?,
            LEDGER_LIMIT,
        )?;
        Ok((file, published_at))
    }
}
