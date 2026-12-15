//! Infer a display label from the scan's existing directory summaries. Do not
//! propagate cleanup advice, change persistent facts, or reopen files here.
use super::{Entry, Facts, Index, Kind, Role};
use std::{cmp::Reverse, path::Path};

const MAX_DEPTH: usize = 3;
const MAX_VISITS: usize = 128;
const MAX_SIBLINGS: usize = 48;
const TOP: usize = 8;

pub(super) fn infer(entry: &Entry, facts: Facts, index: &Index) -> Option<Role> {
    if !entry.is_dir
        || entry.size == 0
        || !matches!(
            entry.kind,
            Kind::Other | Kind::Dev | Kind::Apps | Kind::Media | Kind::Docs | Kind::Installers
        )
    {
        return None;
    }
    let mut budget = MAX_VISITS;
    let role = survey(&entry.path, entry.size, facts, index, 0, &mut budget)?;
    // Do not displace an established category based on a child alone.
    (entry.kind == Kind::Other || role.kind() == entry.kind).then_some(role)
}

fn survey(
    path: &Path,
    bytes: u64,
    facts: Facts,
    index: &Index,
    depth: usize,
    budget: &mut usize,
) -> Option<Role> {
    if facts.unity() {
        return Some(Role::Unity);
    }
    if facts.software() && !facts.has_sources() {
        return Some(Role::Application);
    }
    let mut frontend = false;
    let mut backend = false;
    let mut node = false;
    let mut app = false;
    let mut support = 0;
    let mut branches = Vec::new();
    let mut seen = 0;
    let mut children_size = 0u64;
    if depth < MAX_DEPTH && *budget > 0 {
        for (part, total) in index.children_of(path).take(MAX_SIBLINGS.min(*budget)) {
            *budget -= 1;
            seen += 1;
            children_size = children_size.saturating_add(total.bytes);
            match part.to_string_lossy().to_ascii_lowercase().as_str() {
                "frontend" | "front-end" => frontend = true,
                "backend" | "back-end" => backend = true,
                "node_modules" => {
                    node = true;
                    continue;
                }
                ".git" | ".venv" | "venv" | ".npm" | "__pycache__" | "target" | "obj"
                | "locales" => continue,
                "app" | "application" => app = true,
                "logs" | "log" | "cache" | "web" | "config" | "resources" => {
                    support += 1;
                    continue;
                }
                _ => (),
            }
            if total.bytes > 0 && (total.skipped == 0 || total.facts.project_marker()) {
                branches.push((part, total));
            }
        }
    }
    if frontend
        && backend
        && (facts.has_sources() || branches.iter().any(|(_, t)| t.facts.has_sources()))
    {
        return Some(Role::FullStack);
    }
    if node && facts.has_sources() {
        return Some(Role::Node);
    }
    if facts.has_sources() {
        return Some(Role::Project);
    }
    if facts.executable() {
        return Some(Role::Programs);
    }
    // Application data can be split between an app payload and a sibling
    // profile. Require both, rather than treating any directory named app as data.
    if app
        && support < 2
        && depth + 1 < MAX_DEPTH
        && branches.iter().any(|(_, t)| t.facts.file_mix()[2] > 0)
    {
        for (part, _) in branches.iter().take(TOP) {
            for (child, _) in index.children_of(&path.join(part)).take(8.min(*budget)) {
                *budget -= 1;
                if matches!(
                    child.to_string_lossy().to_ascii_lowercase().as_str(),
                    "logs" | "cache" | "web"
                ) {
                    support += 1;
                }
            }
        }
    }
    if app && support >= 2 {
        return Some(Role::AppData);
    }
    if facts.virtual_disk() {
        return Some(Role::VirtualDisk);
    }
    if facts.model_weights() {
        return Some(Role::Models);
    }
    if facts.creative_project() {
        return Some(Role::Creative);
    }
    // A few readmes must not outweigh gigabytes of unknown descendants.
    let (files, folders) = facts.direct_counts();
    if folders == 0 || (seen == usize::from(folders) && children_size <= bytes / 3) {
        if facts.libraries() && files > 1 {
            return Some(Role::Components);
        }
        if let Some(kind) = facts.dominant_files() {
            return match kind {
                Kind::Docs => Some(Role::Documents),
                Kind::Media => Some(Role::Media),
                Kind::Installers => Some(Role::Packages),
                _ => None,
            };
        }
    }
    // Only independent siblings vote. Unvisited or unrelated bytes still
    // count against consensus. A single child may explain a thin wrapper,
    // but should not rename a broad collection containing a few projects.
    branches.sort_unstable_by_key(|(_, t)| Reverse(t.bytes));
    // A small workspace can contain binaries much larger than its source.
    // Accept independent evidence of a project and adjacent code in that
    // case, but never infer the purpose of a large unrelated collection.
    let mut markers = 0;
    let mut sources = 0;
    let mut votes = Vec::new();
    for (part, total) in branches.into_iter().take(TOP) {
        markers += usize::from(total.facts.project_marker());
        sources += usize::from(total.facts.has_sources());
        if let Some(role) = survey(
            &path.join(part),
            total.bytes,
            total.facts,
            index,
            depth + 1,
            budget,
        ) {
            votes.push((role, total.bytes));
        }
    }
    let total = u128::from(bytes);
    if folders <= 8 && files <= 8 && markers > 0 && sources >= 2 {
        let related: u128 = votes
            .iter()
            .filter(|(r, _)| matches!(r.kind(), Kind::Dev | Kind::Apps | Kind::Installers))
            .map(|(_, n)| u128::from(*n))
            .sum();
        if related * 10 >= total * 9 {
            return Some(if markers > 1 {
                Role::Projects
            } else {
                Role::Project
            });
        }
    }
    for (role, _) in &votes {
        let same = || votes.iter().filter(|(r, _)| r.kind() == role.kind());
        let count = same().count();
        let weight: u128 = same().map(|(_, n)| u128::from(*n)).sum();
        // Coexisting kinds require 90% support. Tiny previews and readmes
        // don't veto a project but two comparable branches stay unclassified.
        let dominant = if votes.len() > count {
            weight * 10 >= total * 9
        } else {
            weight * 3 >= total * 2
        };
        if !dominant || (count == 1 && folders > 3) {
            continue;
        }
        if count == 1 {
            return Some(role.clone());
        }
        return match role.kind() {
            Kind::Dev if same().all(|(r, _)| *r != Role::Models) => Some(Role::Project),
            _ if same().all(|(r, _)| r == role) => Some(role.clone()),
            Kind::Apps if same().all(|(r, _)| matches!(r, Role::Programs | Role::Application)) => {
                Some(Role::Programs)
            }
            Kind::Media => Some(Role::Media),
            _ => None,
        };
    }
    None
}
