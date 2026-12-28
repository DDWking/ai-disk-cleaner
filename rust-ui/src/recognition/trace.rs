//! Development binary only. Retain the final decision per path, never free text.
use dashao_huo::ai::Event;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io, path::Path};

fn key(path: &Path) -> Option<String> {
    let text = path.to_str()?.replace('/', "\\");
    let clean = text
        .strip_prefix(r"\\?\")
        .unwrap_or(&text)
        .trim_end_matches('\\')
        .to_lowercase();
    Some(format!("{:x}", Sha256::digest(clean.as_bytes()))[..32].to_owned())
}

#[derive(Default)]
pub(super) struct Session {
    rows: BTreeMap<String, Value>,
    failed: usize,
}

impl Session {
    pub(super) fn observe(&mut self, event: &Event) {
        match event {
            Event::Identified {
                path,
                decision,
                cached,
                ..
            } => {
                let Some(id) = key(path) else { return };
                let text = decision.purpose.to_lowercase();
                let words: Vec<_> = include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../testing/ai/vocabulary.txt"
                ))
                .split_whitespace()
                .filter(|word| text.contains(word))
                .collect();
                self.rows
                    .insert(id, json!({"words": words, "cached": cached}));
            }
            Event::Failed { count, .. } => self.failed += count,
            _ => (),
        }
    }

    pub(super) fn publish(self) -> io::Result<()> {
        let exe = std::env::current_exe()?;
        let dir = exe.with_file_name("traces");
        fs::create_dir_all(&dir)?;
        let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%f").to_string();
        let file = dir.join(format!("{stamp}-{}.json", std::process::id()));
        let tmp = file.with_extension("part");
        let mut output = fs::File::create_new(&tmp)?;
        serde_json::to_writer(
            &mut output,
            &json!({"schema":"dev-recognition-v1", "rows": self.rows, "failed": self.failed}),
        )?;
        drop(output);
        fs::rename(tmp, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dashao_huo::ai::Decision;

    #[core::prelude::v1::test]
    fn refinement_replaces_cached_result_without_free_text() {
        let mut session = Session::default();
        for (name, cached) in [(r"\\?\X:\Test\", true), ("x:/test", false)] {
            session.observe(&Event::Identified {
                path: name.into(),
                cached,
                entry: dashao_huo::model::Entry {
                    path: name.into(),
                    name: "Test".into(),
                    is_dir: true,
                    size: 1,
                    complete: true,
                    modified: None,
                    kind: dashao_huo::model::Kind::Other,
                    advice: dashao_huo::model::Advice::Review,
                },
                decision: Decision {
                    purpose: "private-example Python 虚拟环境".into(),
                    ..Default::default()
                },
                stamp: None,
            });
        }
        assert_eq!(session.rows.len(), 1);
        let row = session.rows.values().next().unwrap();
        assert_eq!(row["cached"], false);
        assert!(row.to_string().contains("python"));
        assert!(!row.to_string().contains("private"));
    }
}
