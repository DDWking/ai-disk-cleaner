//! Unlike the fast-start index, the last two completed root measurements do
//! not expire after 30 minutes. Only digests of names and sizes reach disk.
use super::{Index, Stamp, location, stage};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::File,
    io::{self, Read},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
const LIMIT: usize = 4096;
const MAX_FILE: usize = 8 + 2 * (4 + LIMIT * 40) + 4;
const MAGIC: &[u8; 8] = b"DSHGROW1";
type Sizes = BTreeMap<[u8; 32], u64>;

fn volume(stamp: Stamp) -> [u8; 32] {
    Sha256::new()
        .chain_update(stamp.volume.guid)
        .chain_update(stamp.volume.serial.to_le_bytes())
        .chain_update([u8::from(stamp.admin)])
        .finalize()
        .into()
}
fn key(id: &[u8; 32], name: &OsStr) -> [u8; 32] {
    Sha256::new()
        .chain_update(id)
        .chain_update(name.as_encoded_bytes())
        .finalize()
        .into()
}
fn encode(now: &Sizes, prior: &Sizes) -> Vec<u8> {
    let mut data = MAGIC.to_vec();
    for sizes in [now, prior] {
        data.extend_from_slice(&(sizes.len() as u32).to_le_bytes());
        for (k, v) in sizes {
            data.extend_from_slice(k);
            data.extend_from_slice(&v.to_le_bytes());
        }
    }
    data.extend_from_slice(&crc32fast::hash(&data).to_le_bytes());
    data
}
fn decode(bytes: &[u8]) -> Option<(Sizes, Sizes)> {
    let (body, check) = bytes.split_last_chunk::<4>()?;
    if bytes.len() > MAX_FILE || crc32fast::hash(body) != u32::from_le_bytes(*check) {
        return None;
    }
    let mut input = body.strip_prefix(MAGIC)?;
    let mut read = || {
        let count = u32::from_le_bytes(super::take(&mut input)?) as usize;
        if count > LIMIT {
            return None;
        }
        let mut sizes = Sizes::new();
        for _ in 0..count {
            if sizes
                .insert(
                    super::take(&mut input)?,
                    u64::from_le_bytes(super::take(&mut input)?),
                )
                .is_some()
            {
                return None;
            }
        }
        Some(sizes)
    };
    let pair = (read()?, read()?);
    input.is_empty().then_some(pair)
}

impl Index {
    pub(crate) fn growth_history(
        &self,
        measured: bool,
        fallback: &[(PathBuf, u64)],
        cancel: &AtomicBool,
    ) -> io::Result<Vec<(PathBuf, u64)>> {
        let Some(stamp) = self.snapshot else {
            return Ok(Vec::new());
        };
        let root = self.root();
        if !self.is_complete() || !Stamp::capture(root).is_some_and(|now| stamp.same_volume(now)) {
            return Ok(Vec::new());
        }
        let Some(store) = location(root) else {
            return Ok(Vec::new());
        };
        let id = volume(stamp);
        let tag = format!("{:x}", Sha256::digest(id));
        let file = store.with_file_name(format!("growth-{tag}.bin"));
        self.compare_history(&file, &id, measured, fallback, cancel, || {
            Stamp::capture(root).is_some_and(|now| stamp.same_volume(now))
        })
    }
    fn compare_history(
        &self,
        file: &Path,
        id: &[u8; 32],
        measured: bool,
        fallback: &[(PathBuf, u64)],
        cancel: &AtomicBool,
        current_volume: impl Fn() -> bool,
    ) -> io::Result<Vec<(PathBuf, u64)>> {
        let root = self.root();
        let stored = match File::open(file) {
            Ok(f) => {
                let mut buffer = Vec::new();
                f.take((MAX_FILE + 1) as u64).read_to_end(&mut buffer)?;
                decode(&buffer)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let mut paths = BTreeMap::new();
        let mut current = Sizes::new();
        for (name, total) in self
            .children_of(root)
            .filter(|(_, t)| t.skipped == 0)
            .take(LIMIT)
        {
            if cancel.load(Ordering::Relaxed) {
                return Ok(Vec::new());
            }
            let hash = key(id, name);
            paths.insert(hash, root.join(name));
            current.insert(hash, total.bytes);
        }
        let previous = match stored {
            Some((last, prior)) if !measured && current == last => prior,
            Some((last, _)) => last,
            None => fallback
                .iter()
                .filter_map(|(p, n)| Some((key(id, p.file_name()?), *n)))
                .collect(),
        };
        if measured
            && !cancel.load(Ordering::Acquire)
            && !stage(file, &encode(&current, &previous), |temp| {
                if cancel.load(Ordering::Acquire) || !current_volume() {
                    return Ok(false);
                }
                std::fs::rename(temp, file)?;
                Ok(true)
            })?
        {
            return Ok(Vec::new());
        }
        Ok(paths
            .into_iter()
            .filter_map(|(k, path)| previous.get(&k).map(|old| (path, *old)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_new_measurements_advance_history_and_cached_reads_replay_the_delta() {
        let dir = std::env::temp_dir().join(format!("dsh-growth-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("sample.bin");
        let root = Path::new(r"Q:\");
        let path = root.join("sample");
        let id = [4; 32];
        let stop = AtomicBool::new(false);
        let run = |bytes, measure, valid| {
            let mut index = Index::empty(root, None);
            let folder = index.insert(0, "sample".into()).unwrap();
            index.set(
                folder,
                crate::index::Total {
                    bytes,
                    ..Default::default()
                },
            );
            let skipped = index.insert(0, "partial".into()).unwrap();
            index.set(
                skipped,
                crate::index::Total {
                    bytes,
                    skipped: 1,
                    ..Default::default()
                },
            );
            index
                .compare_history(&file, &id, measure, &[], &stop, || valid)
                .unwrap()
        };
        assert!(run(10, true, true).is_empty());
        assert_eq!(run(20, true, true), [(path.clone(), 10)]);
        assert_eq!(run(20, false, true), [(path.clone(), 10)]);
        assert!(run(30, true, false).is_empty());
        stop.store(true, Ordering::Release);
        assert!(run(40, true, true).is_empty());
        stop.store(false, Ordering::Release);
        assert_eq!(run(50, true, true), [(path, 20)]);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn restart_history_survives_expiry_without_names_or_cross_volume_reuse() {
        let mut stamp = Stamp {
            time: 123,
            admin: false,
            volume: super::super::Volume {
                guid: [b'1'; 36],
                serial: 123,
            },
        };
        let folder = OsStr::new("Private-project-name");
        let hash = key(&volume(stamp), folder);
        let current = Sizes::from([(hash, 3 << 30)]);
        let previous = Sizes::from([(hash, 2)]);
        let mut bytes = encode(&current, &previous);
        stamp.time += 86400;
        let (now, old) = decode(&bytes).unwrap();
        assert_eq!(
            now[&hash] - old[&key(&volume(stamp), folder)],
            (3 << 30) - 2
        );
        assert!(!String::from_utf8_lossy(&bytes).contains("Private-project-name"));
        stamp.admin = true;
        assert!(!old.contains_key(&key(&volume(stamp), folder)));
        stamp.admin = false;
        stamp.volume.serial += 1;
        assert!(!old.contains_key(&key(&volume(stamp), folder)));
        bytes[15] ^= 1;
        assert!(decode(&bytes).is_none());
    }
}
