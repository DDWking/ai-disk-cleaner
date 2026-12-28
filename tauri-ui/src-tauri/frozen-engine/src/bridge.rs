// Narrow read-only access inside B's ai/evidence/indexed.rs. All paths stay local.
use super::{Entry, Facts, Index, KeepList, Privacy, Scope, Total, scan};
use crate::{identity, model};
use std::{fs, path::Path, sync::atomic::AtomicBool};

pub struct Names(Privacy);
impl Names {
    pub fn new(key: &str) -> Self {
        Self(Privacy::new(key))
    }
    // a408a05 ai/evidence.rs:26–128,155–183,216–218, including Users profiles.
    pub fn name(&self, path: &Path) -> Option<String> {
        self.0.name(path)
    }
}

pub fn complete(index: &Index, root: &Path) -> bool {
    root.is_absolute() && index.root() == root && index.is_complete()
}
pub fn live(path: &Path) -> bool {
    super::live_dir(path)
}
pub fn link(meta: &fs::Metadata) -> bool {
    scan::is_link(meta)
}
pub fn specific(role: &identity::Role) -> bool {
    role.specific()
}
pub fn context(scope: &Scope, path: &Path) -> Option<&'static str> {
    super::context(scope, path)
}
pub fn private(path: &Path) -> bool {
    path.ancestors()
        .filter_map(Path::file_name)
        .any(|part| super::private(&part.to_string_lossy().to_ascii_lowercase()))
}
pub fn permitted(scope: &Scope, path: &Path) -> bool {
    super::permitted(scope, path)
}
pub fn eligible(entry: &Entry, keep: &KeepList) -> bool {
    super::eligible(entry, keep)
}
pub fn read_keep(path: &Path) -> Result<KeepList, String> {
    KeepList::open(path.to_owned())
}

pub struct Node<'a> {
    pub name: &'a std::ffi::OsStr,
    total: Total,
}
pub fn children<'a>(index: &'a Index, parent: &Path) -> impl Iterator<Item = Node<'a>> {
    index
        .children_of(parent)
        .map(|(name, total)| Node { name, total })
}
impl Node<'_> {
    pub fn bytes(&self) -> u64 {
        self.total.bytes
    }
    pub fn entry(&self, parent: &Path) -> Entry {
        super::directory(parent.join(self.name), self.total)
    }
    pub fn primary(&self, item: &Entry, index: &Index) -> Option<identity::Role> {
        identity::primary(item, self.total.facts, index)
    }
    // B ai/evidence/indexed.rs:177–261,325–347.
    pub fn boundary(&self, item: &Entry, inside_app: bool) -> Boundary {
        let name = item.name.to_ascii_lowercase();
        let internal = inside_app && super::component(&name);
        Boundary {
            group: super::collection(&name),
            internal,
            identity: !internal && self.total.facts.identity(),
            standalone: item.advice == model::Advice::Clean
                || matches!(
                    name.as_str(),
                    "cache"
                        | "caches"
                        | "code cache"
                        | "gpucache"
                        | "logs"
                        | "log"
                        | "temp"
                        | "tmp"
                        | "缓存"
                ),
        }
    }
}
pub struct Boundary {
    pub group: bool,
    pub internal: bool,
    pub identity: bool,
    pub standalone: bool,
}

// B insight.rs:356–372 returns only the fixed EvidencePolicy marker vocabulary.
pub struct Summary(Facts);
impl Summary {
    pub fn markers(&self) -> impl Iterator<Item = &'static str> {
        self.0.markers()
    }
    pub fn mix(&self) -> [u16; 3] {
        self.0.file_mix()
    }
}
pub fn summary(index: &Index, path: &Path) -> Option<Summary> {
    index
        .get(path)
        .filter(|t| t.skipped == 0)
        .map(|t| Summary(t.facts))
}

pub struct Products<'a> {
    #[cfg(windows)]
    resolver: identity::product::Resolver<'a>,
    #[cfg(not(windows))]
    _stop: &'a AtomicBool,
}
impl<'a> Products<'a> {
    pub fn new(stop: &'a AtomicBool) -> Self {
        Self {
            #[cfg(windows)]
            resolver: identity::product::Resolver::new(stop),
            #[cfg(not(windows))]
            _stop: stop,
        }
    }
    pub fn known(&mut self, item: &Entry, index: &Index) -> bool {
        #[cfg(windows)]
        if let Some(total) = index.get(&item.path)
            && let Some(role @ (identity::Role::Application | identity::Role::Programs)) =
                identity::detect(item, total.facts, index)
        {
            return self
                .resolver
                .refine(item, total.facts, index, role)
                .specific();
        }
        false
    }
}
