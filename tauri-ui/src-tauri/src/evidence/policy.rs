//! EvidencePolicy v1, B a408a05 rust-ui/src/ai/evidence/indexed.rs:18–21,177–439.
//! Keep traversal separate from admission: a skipped sibling need not hide a good branch.
use super::*;
use dashao_huo::model::{self, Advice, Entry, Kind};
use std::{cmp::Reverse, path::Component};

const MIN_BYTES: u64 = 10 * 1024 * 1024;
const SMALL_LIMIT: usize = 24;

pub(super) struct Selection {
    pub entry: Entry,
    pub bucket: Bucket,
}

#[derive(Default)]
struct Walk {
    normal: Vec<Selection>,
    small: BTreeMap<(Reverse<u64>, PathBuf), Selection>,
    skipped: Exclusions,
}

impl Context<'_> {
    pub fn exclusion(&self, path: &Path) -> Option<&'static str> {
        if bridge::private(path) {
            return Some("private");
        }
        if !bridge::permitted(&self.scope, path) {
            return Some("manualOrOutside");
        }
        if self.scan.protections.keep.covering(path).is_some() {
            return Some("kept");
        }
        None
    }

    // B ai/evidence.rs:220–228 + direct scan flags and insight classification.
    pub fn blocked(&self, item: &Entry) -> Option<&'static str> {
        if !item.is_dir {
            return Some("file");
        }
        if !item.complete
            || self
                .scan
                .direct
                .get(&item.path)
                .is_some_and(|e| !e.complete)
        {
            return Some("incomplete");
        }
        if self.scan.protections.keep.covers(&item.path) {
            return Some("kept");
        }
        if self.scan.protected(&item.path) || !bridge::eligible(item, &self.scan.protections.keep) {
            return Some("protected");
        }
        None
    }

    pub fn select(&self) -> (Vec<Selection>, Exclusions) {
        let mut walk = Walk::default();
        walk.visit(self, &self.scope.root, 1, false, false, None);
        let mut found = walk.normal;
        found.extend(walk.small.into_values());
        found.sort_unstable_by(|a, b| {
            b.entry
                .size
                .cmp(&a.entry.size)
                .then_with(|| a.entry.path.cmp(&b.entry.path))
        });
        // B :420–439: a single bounded Windows resolver per sorted candidate set.
        let mut products = bridge::Products::new(&self.scan.stop);
        found.retain(|row| {
            let known = products.known(&row.entry, self.index);
            if known {
                count(&mut walk.skipped, "localIdentity");
            }
            !known
        });
        (found, walk.skipped)
    }
}

impl Walk {
    fn visit(
        &mut self,
        ctx: &Context<'_>,
        parent: &Path,
        depth: u8,
        inside_app: bool,
        extended: bool,
        inherited: Option<Bucket>,
    ) {
        for node in bridge::children(ctx.index, parent) {
            if ctx.stopped() {
                return;
            }
            let small = node.bytes() < MIN_BYTES;
            if node.bytes() == 0 || (small && depth != 1) {
                count(&mut self.skipped, "size");
                continue;
            }
            let mut parts = Path::new(node.name).components();
            if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some() {
                count(&mut self.skipped, "manualOrOutside");
                continue;
            }
            let path = parent.join(node.name);
            if let Some(reason) = ctx.exclusion(&path) {
                count(&mut self.skipped, reason);
                continue;
            }
            let Some(bucket) =
                inherited.or_else(|| ctx.scan.direct.get(&path).map(bucket_from_entry))
            else {
                count(&mut self.skipped, "unlisted");
                continue;
            };
            let item = node.entry(parent);
            let boundary = node.boundary(&item, inside_app);
            let independent = boundary.group || boundary.standalone || boundary.identity;
            if depth > 3 && !extended && !independent && !inside_app {
                count(&mut self.skipped, "depth");
                continue;
            }
            if !bridge::live(&path) {
                count(&mut self.skipped, "missingOrLink");
                continue;
            }
            let app_part = inside_app && !independent;
            if !small
                && depth < 6
                && !boundary.internal
                && !matches!(item.name.to_ascii_lowercase().as_str(), "venv" | ".venv")
                && (boundary.group || model::analyze(&item).1 != Advice::Protected)
            {
                self.visit(
                    ctx,
                    &path,
                    depth + 1,
                    app_part || (boundary.identity && !boundary.group),
                    boundary.group,
                    Some(bucket),
                );
            }
            if app_part {
                count(&mut self.skipped, "internal");
            } else if let Some(reason) = ctx.blocked(&item) {
                count(&mut self.skipped, reason);
            } else if ctx.scan.known(&path)
                || node
                    .primary(&item, ctx.index)
                    .is_some_and(|r| small || bridge::specific(&r))
            {
                count(&mut self.skipped, "localIdentity");
            } else if small && item.kind != Kind::Other {
                count(&mut self.skipped, "smallKnownKind");
            } else if small {
                self.small.insert(
                    (Reverse(item.size), path),
                    Selection {
                        entry: item,
                        bucket,
                    },
                );
                if self.small.len() > SMALL_LIMIT {
                    self.small.pop_last();
                    count(&mut self.skipped, "smallLimit");
                }
            } else {
                self.normal.push(Selection {
                    entry: item,
                    bucket,
                });
            }
        }
    }
}
