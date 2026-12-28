use super::{Decision, ObjectStamp, SYSTEM, evidence::Privacy};
use crate::{ai_config::Config, model::Entry};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_ROWS: usize = 16_384;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const TTL: u64 = 30 * 86_400;
type Records = BTreeMap<String, (u64, Decision)>;

// Local identifiers are hashed with the exact provider and evidence. Neither
// the path nor the provider configuration is written to the cache.
pub(super) fn fingerprint(config: &Config, item: &Entry, card: &Value) -> String {
    let mut hash = Sha256::new();
    for bytes in [
        SYSTEM.as_bytes(),
        config.provider.as_bytes(),
        config.protocol.key().as_bytes(),
        config.endpoint.as_bytes(),
        config.model.as_bytes(),
        item.path.as_os_str().as_encoded_bytes(),
        &item.size.to_le_bytes(),
        &item
            .modified
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos())
            .to_le_bytes(),
        card.to_string().as_bytes(),
    ] {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    format!("{:x}", hash.finalize())
}

pub(crate) fn directory() -> Option<PathBuf> {
    match env::var("DASHAOHUO_CONFIG_DIR") {
        Ok(s) if !s.trim().is_empty() => Some(PathBuf::from(s.trim())),
        Err(env::VarError::NotUnicode(_)) => None,
        _ => {
            Some(PathBuf::from(env::var_os("APPDATA").filter(|s| !s.is_empty())?).join("DashaoHuo"))
        }
    }
}

pub(super) fn file() -> Option<PathBuf> {
    Some(directory()?.join("rust-decisions-v2.json"))
}

pub(super) struct Cache {
    path: Option<PathBuf>,
    rows: Records,
    // Local metadata snapshot recorded with each decision. Kept next to the
    // decision row (not in the hashed key) so legacy rows still load and a
    // same-size/same-time replacement with a different local object identity
    // cannot reuse the old recorded answer.
    objects: BTreeMap<String, ObjectStamp>,
    // A refined decision depends on both the initial and the richer card.
    deeper: BTreeMap<String, String>,
    stamp: u64,
}

impl Cache {
    pub(super) fn open(path: Option<PathBuf>, privacy: &Privacy) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let records: Vec<(String, u64, Value)> = path
            .as_ref()
            .and_then(|p| {
                let meta = fs::symlink_metadata(p).ok()?;
                if !meta.is_file() || crate::scan::is_link(&meta) || meta.len() > MAX_BYTES {
                    return None;
                }
                let input = fs::File::open(p).ok()?.take(MAX_BYTES + 1);
                serde_json::from_reader(input).ok()
            })
            .unwrap_or_default();
        let mut deeper = BTreeMap::new();
        let parsed: Vec<_> = records
            .into_iter()
            .take(MAX_ROWS)
            .filter(|(hash, ts, _)| {
                hash.len() == 64
                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
                    && stamp.checked_sub(*ts).is_some_and(|age| age < TTL)
            })
            .filter_map(|(hash, ts, row)| {
                let decision = Decision::read(&row, privacy)?;
                let object = match row.get("object") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(ObjectStamp::from_json(value)?),
                };
                if let Some(key) = row.get("deeper") {
                    let key = key.as_str()?;
                    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return None;
                    }
                    deeper.insert(hash.clone(), key.to_owned());
                }
                Some((hash, ts, decision, object))
            })
            .collect();
        let mut rows = BTreeMap::new();
        let mut objects = BTreeMap::new();
        for (hash, ts, decision, object) in parsed {
            if let Some(object) = object {
                objects.insert(hash.clone(), object);
            }
            rows.insert(hash, (ts, decision));
        }
        Self {
            path,
            rows,
            objects,
            deeper,
            stamp,
        }
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(super) fn get(&self, key: &str) -> Option<&Decision> {
        self.rows.get(key).map(|(_, decision)| decision)
    }

    pub(super) fn object(&self, key: &str) -> Option<&ObjectStamp> {
        self.objects.get(key)
    }

    pub(super) fn insert(&mut self, key: String, decision: Decision, object: Option<ObjectStamp>) {
        self.deeper.remove(&key);
        if let Some(object) = object {
            self.objects.insert(key.clone(), object);
        } else {
            self.objects.remove(&key);
        }
        self.rows.insert(key, (self.stamp, decision));
    }

    pub(super) fn deep_key(&self, key: &str) -> Option<&str> {
        self.deeper.get(key).map(String::as_str)
    }

    pub(super) fn refine(
        &mut self,
        key: String,
        deep: String,
        decision: Decision,
        object: Option<ObjectStamp>,
    ) {
        self.deeper.insert(key.clone(), deep);
        if let Some(object) = object {
            self.objects.insert(key.clone(), object);
        } else {
            self.objects.remove(&key);
        }
        self.rows.insert(key, (self.stamp, decision));
    }

    // Best-effort atomic replace. A busy cache must not interrupt analysis.
    pub(super) fn save(&self) {
        let Some(path) = &self.path else { return };
        // Newer structured records are larger than purpose strings. Keep the
        // newest complete records that fit instead of freezing a full cache.
        let mut order: Vec<_> = self.rows.iter().collect();
        order.sort_unstable_by_key(|(_, (time, _))| std::cmp::Reverse(*time));
        let mut bytes = vec![b'['];
        for (hash, (time, decision)) in order.into_iter().take(MAX_ROWS) {
            let before = bytes.len();
            if before > 1 {
                bytes.push(b',');
            }
            let mut record = decision.record();
            if let Some(deep) = self.deep_key(hash) {
                record["deeper"] = Value::String(deep.to_owned());
            }
            if let Some(object) = self.objects.get(hash) {
                record["object"] = object.to_json();
            }
            if serde_json::to_writer(&mut bytes, &(hash, time, record)).is_err() {
                return;
            }
            if bytes.len() as u64 >= MAX_BYTES {
                bytes.truncate(before);
                break;
            }
        }
        bytes.push(b']');
        if path
            .parent()
            .is_none_or(|dir| fs::create_dir_all(dir).is_err())
        {
            return;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let Ok(mut out) = fs::File::create_new(&tmp) else {
            return;
        };
        let result = out.write_all(&bytes);
        drop(out);
        if result.is_err() || fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}
