//! Scoped to a single user-initiated recognition, including parallel batches.
//! The stored history contains drive letters and aggregate usage only.
use super::{Staged, directory};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[derive(Default, Clone)]
pub struct RequestMeter(Arc<[AtomicU64; 2]>);
impl RequestMeter {
    pub(crate) fn sent(&self) {
        self.0[0].fetch_add(1, Ordering::Relaxed);
    }
    pub(crate) fn received(&self) {
        self.0[1].fetch_add(1, Ordering::Relaxed);
    }
    pub fn counts(&self) -> (u64, u64) {
        (
            self.0[0].load(Ordering::Relaxed),
            self.0[1].load(Ordering::Relaxed),
        )
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct DriveUsage {
    pub requests: u64,
    pub input: u64,
    pub output: u64,
}
impl DriveUsage {
    pub fn disk(root: &Path) -> Option<u8> {
        match root.as_os_str().as_encoded_bytes() {
            [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic() => {
                Some(letter.to_ascii_uppercase())
            }
            _ => None,
        }
    }
    fn filename(disk: u8) -> Option<String> {
        disk.is_ascii_uppercase()
            .then(|| format!("rust-ai-usage-{}.json", char::from(disk)))
    }
    pub fn load(disk: u8) -> Option<Self> {
        Self::read(&directory().ok()?, disk)
    }
    fn read(dir: &Path, disk: u8) -> Option<Self> {
        let path = dir.join(Self::filename(disk)?);
        if fs::metadata(&path).ok()?.len() > 1024 {
            return None;
        }
        let row: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        Some(Self {
            requests: row["requests"].as_u64()?,
            input: row["input"].as_u64()?,
            output: row["output"].as_u64()?,
        })
    }
    pub fn save(self, disk: u8) -> bool {
        directory().is_ok_and(|dir| self.write(&dir, disk).is_some())
    }
    fn write(self, dir: &Path, disk: u8) -> Option<()> {
        let file = Self::filename(disk)?;
        fs::create_dir_all(dir).ok()?;
        let mut stage = Staged::new(dir, &file).ok()?;
        stage
            .write(&json!({"requests":self.requests,"input":self.input,"output":self.output}))
            .ok()?;
        stage.publish().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_history_overwrites_only_the_current_drive_and_counts_failed_attempts() {
        let meter = RequestMeter::default();
        let other = meter.clone();
        meter.sent();
        other.sent();
        other.received();
        assert_eq!(meter.counts(), (2, 1));
        let dir = std::env::temp_dir().join(format!("usage-{}", std::process::id()));
        let disk = DriveUsage::disk(Path::new(r"q:\workspace\example")).unwrap();
        let old = DriveUsage {
            requests: 2,
            input: 11,
            output: 5,
        };
        let new = DriveUsage {
            requests: 1,
            input: 6,
            output: 3,
        };
        old.write(&dir, disk).unwrap();
        old.write(&dir, b'R').unwrap();
        new.write(&dir, disk).unwrap();
        assert_eq!(DriveUsage::read(&dir, b'Q'), Some(new));
        assert_eq!(DriveUsage::read(&dir, b'R'), Some(old));
        assert_eq!(DriveUsage::disk(Path::new(r"\\other\folder")), None);
        for id in *b"QR" {
            fs::remove_file(dir.join(DriveUsage::filename(id).unwrap())).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
}
