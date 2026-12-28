//! Only this DTO can become an item. No Entry/path/stamp/owner or raw file markers.
use super::*;
use dashao_huo::model::{self, Advice};
use std::{cmp::Reverse, collections::BTreeSet, fs};

const MIX: [&str; 3] = ["media", "docs", "installers"];
// B a408a05 ai/evidence.rs:304–361; do not forward arbitrary extension strings.
const TYPES: &[&str] = &[
    "txt",
    "md",
    "csv",
    "pdf",
    "doc",
    "docx",
    "pptx",
    "xlsx",
    "jpg",
    "jpeg",
    "png",
    "webp",
    "gif",
    "svg",
    "psd",
    "mov",
    "mp4",
    "mkv",
    "mp3",
    "wav",
    "flac",
    "zip",
    "rar",
    "7z",
    "gz",
    "iso",
    "rs",
    "go",
    "cs",
    "sln",
    "csproj",
    "js",
    "ts",
    "html",
    "css",
    "py",
    "java",
    "cpp",
    "json",
    "xml",
    "sql",
    "safetensors",
    "gguf",
    "pak",
    "unity",
    "uproject",
    "log",
    "tmp",
];

#[derive(Serialize, Clone, PartialEq, Eq)]
pub(super) struct EvidenceCard {
    pub id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    dirs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    markers: Vec<&'static str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    mix: BTreeMap<&'static str, u16>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    types: BTreeMap<&'static str, usize>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    below: BTreeSet<&'static str>,
}

fn tags(summary: &bridge::Summary) -> impl Iterator<Item = &'static str> + '_ {
    summary.markers().chain(
        MIX.into_iter()
            .zip(summary.mix())
            .filter_map(|(key, n)| (n > 0).then_some(key)),
    )
}

impl Context<'_> {
    // B ai/evidence/indexed.rs:590–716, contracted to the P0 first-pass fields.
    pub fn card(&self, path: &Path) -> Option<EvidenceCard> {
        if self.stopped()
            || self.exclusion(path).is_some()
            || !path
                .ancestors()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .all(bridge::live)
        {
            return None;
        }
        let facts = bridge::summary(self.index, path)?;
        let name = self.names.name(path);
        let markers: Vec<_> = facts.markers().collect();
        let mix: BTreeMap<_, _> = MIX
            .into_iter()
            .zip(facts.mix())
            .filter(|(_, n)| *n > 0)
            .collect();
        let mut remaining = 5000;
        let mut below = BTreeSet::new();
        let mut dirs = Vec::new();
        for (child, branch, facts) in self.top(path, 5, &mut remaining) {
            dirs.push(child);
            below.extend(tags(&facts));
            for (_, inner, sub) in self.top(&branch, 3, &mut remaining) {
                below.extend(tags(&sub));
                if tags(&sub).next().is_none() {
                    for (_, _, leaf) in self.top(&inner, 1, &mut remaining) {
                        below.extend(tags(&leaf));
                    }
                }
            }
        }
        let mut types = BTreeMap::new();
        if dirs.is_empty() && markers.is_empty() && mix.is_empty() {
            types = self.shallow_types(path);
            if name.is_none() && types.is_empty() {
                return None;
            }
        }
        Some(EvidenceCard {
            id: 1,
            name,
            context: bridge::context(&self.scope, path),
            dirs,
            markers,
            mix,
            types,
            below,
        })
    }

    // Same boundaries as the first pass. No additional names, only extension
    // counts or features from a focused branch. Never exceed 5,000 visits.
    pub fn deeper(&self, item: &Candidate) -> Option<EvidenceCard> {
        let path = &item.entry.path;
        let mut card = item.card.clone();
        if card.types.is_empty() {
            card.types = self.shallow_types(path);
        }
        let mut remaining = 5000;
        for (_, branch, _) in self.top(path, 5, &mut remaining) {
            for (_, _, facts) in self.top(&branch, 5, &mut remaining) {
                card.below.extend(tags(&facts));
            }
        }
        (card != item.card).then_some(card)
    }

    // B ai/evidence/indexed.rs:536–565. Rejected children count against the same budget.
    fn top(
        &self,
        parent: &Path,
        limit: usize,
        remaining: &mut usize,
    ) -> Vec<(String, PathBuf, bridge::Summary)> {
        let mut top = BTreeMap::new();
        for node in bridge::children(self.index, parent).take(*remaining) {
            *remaining -= 1;
            if self.stopped() {
                break;
            }
            if node.bytes() == 0 {
                continue;
            }
            let path = parent.join(node.name);
            if path.parent() != Some(parent) || self.exclusion(&path).is_some() {
                continue;
            }
            let Some(name) = self.names.name(&path) else {
                continue;
            };
            if self.blocked(&node.entry(parent)).is_some() {
                continue;
            }
            top.insert((Reverse(node.bytes()), path), name);
            if top.len() > limit {
                top.pop_last();
            }
        }
        top.into_iter()
            .filter_map(|((_, path), name)| {
                if !bridge::live(&path) {
                    return None;
                }
                let summary = bridge::summary(self.index, &path)?;
                Some((name, path, summary))
            })
            .collect()
    }

    fn shallow_types(&self, path: &Path) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        let Ok(children) = fs::read_dir(path) else {
            return counts;
        };
        for entry in children.take(128).flatten() {
            if self.stopped() {
                break;
            }
            let child = entry.path();
            if self.exclusion(&child).is_some() || self.scan.protections.keep.covers(&child) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&child) else {
                continue;
            };
            if !meta.is_file()
                || bridge::link(&meta)
                || model::classify(&child, false, meta.modified().ok()).1 == Advice::Protected
            {
                continue;
            }
            let Some(ext) = child.extension().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Some(&allowed) = TYPES.iter().find(|s| ext.eq_ignore_ascii_case(s)) {
                *counts.entry(allowed).or_default() += 1;
            }
        }
        let mut sorted: Vec<_> = counts.into_iter().collect();
        sorted.sort_by_key(|(_, n)| Reverse(*n));
        sorted.into_iter().take(8).collect()
    }
}

impl EvidenceCard {
    pub fn facts(&self) -> Vec<String> {
        let mut facts = vec!["完整目录".into()];
        if let Some(name) = &self.name {
            facts.push(format!("过滤后目录名：{name}"));
        }
        if let Some(ctx) = self.context {
            facts.push(format!("环境：{ctx}"))
        }
        if !self.dirs.is_empty() {
            facts.push(format!("代表子目录：{}", self.dirs.join("、")))
        }
        for (name, n) in &self.mix {
            facts.push(format!("本层 {name}：{n}"))
        }
        for (name, n) in &self.types {
            facts.push(format!("采样 {name}：{n}"))
        }
        for tag in &self.markers {
            facts.push(format!("标记：{tag}"))
        }
        for tag in &self.below {
            facts.push(format!("子层：{tag}"))
        }
        facts
    }
}
