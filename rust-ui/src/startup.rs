//! Sequential drive preparation. Run on one worker and transfer finished pages
//! directly to the browser; intermediate directory sizes stay off the UI thread.
use crate::{
    keep::KeepList,
    page::{Page, Status},
    scan::{self, Index, Update},
    tr,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Drive numbers are zero-based indices into the original list of roots.
pub enum Event {
    Started(usize),
    Progress {
        drive: usize,
        visited: u64,
        skipped: u64,
    },
    Ready {
        drive: usize,
        page: Box<Page>,
        index: Option<Arc<Index>>,
    },
    Failed {
        drive: usize,
        reason: String,
    },
    Finished {
        cancelled: bool,
    },
}

pub fn scan_all(
    roots: &[PathBuf],
    keep: &KeepList,
    stop: &AtomicBool,
    mut send: impl FnMut(Event),
) {
    let cancelled = || stop.load(Ordering::Relaxed);
    for (drive, path) in roots.iter().enumerate() {
        if cancelled() {
            break;
        }
        send(Event::Started(drive));
        if cancelled() {
            break;
        }
        // Empty paths denote the browser's synthetic sample, never a disk.
        if !path.is_absolute() {
            send(Event::Failed {
                drive,
                reason: tr!("无效的磁盘或目录路径").into(),
            });
            continue;
        }
        let mut page = Box::new(Page::new(path.clone()));
        let mut index = None;
        scan::browse(path, stop, None, false, |update| {
            if cancelled() {
                return;
            }
            match update {
                Update::Indexed(value) => index = Some(value),
                Update::Progress(visited, skipped) => {
                    page.apply_with_keep(update, keep);
                    send(Event::Progress {
                        drive,
                        visited,
                        skipped,
                    });
                }
                other => page.apply_with_keep(other, keep),
            }
        });
        if cancelled() {
            break;
        }
        page.finish_batch();
        match page.status {
            Status::Ready => send(Event::Ready { drive, page, index }),
            Status::Error(reason) => send(Event::Failed { drive, reason }),
            _ => send(Event::Failed {
                drive,
                reason: tr!("磁盘扫描未完成").into(),
            }),
        }
    }
    send(Event::Finished {
        cancelled: cancelled(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::Filter;
    use std::fs;

    #[test]
    fn prepares_sorted_pages_and_indexes_across_a_failed_root() {
        let root = std::env::temp_dir().join(format!("startup-roots-{}", std::process::id()));
        let first = root.join("first");
        let third = root.join("third");
        let folder = first.join("data");
        for dir in [&root, &first, &third, &folder] {
            fs::create_dir(dir).unwrap();
        }
        fs::write(first.join("small.txt"), b"ab").unwrap();
        fs::write(folder.join("large.dll"), b"1234567").unwrap();
        fs::write(third.join("only.txt"), b"abc").unwrap();

        let mut events = Vec::new();
        scan_all(
            &[first.clone(), root.join("missing"), third.clone()],
            &KeepList::default(),
            &AtomicBool::new(false),
            |event| events.push(event),
        );
        for file in [
            first.join("small.txt"),
            folder.join("large.dll"),
            third.join("only.txt"),
        ] {
            fs::remove_file(file).unwrap();
        }
        for dir in [&folder, &first, &third, &root] {
            fs::remove_dir(dir).unwrap();
        }

        let mut delivered = vec![];
        for event in events {
            match event {
                Event::Ready { drive, page, index } => {
                    assert_eq!(page.status, Status::Ready);
                    if drive == 0 {
                        assert_eq!(page.path, first);
                        assert_eq!(page.totals[&Filter::All], 9);
                        assert_eq!(page.entries[page.visible[0]].path, folder);
                        assert_eq!(index.unwrap().get(&folder).unwrap().bytes, 7);
                    } else {
                        assert_eq!(page.path, third);
                        assert_eq!(page.totals[&Filter::All], 3);
                    }
                    delivered.push((drive, true));
                }
                Event::Failed { drive, reason } => {
                    assert!(!reason.is_empty());
                    delivered.push((drive, false));
                }
                Event::Finished { cancelled } => assert!(!cancelled),
                _ => (),
            }
        }
        assert_eq!(delivered, [(0, true), (1, false), (2, true)]);
    }

    #[test]
    fn cancelling_from_progress_discards_current_page_and_remaining_drives() {
        let dir = std::env::temp_dir().join(format!("startup-stop-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let stop = AtomicBool::new(false);
        let mut events = Vec::new();
        scan_all(
            &[dir.clone(), dir.join("next")],
            &KeepList::default(),
            &stop,
            |event| {
                if matches!(event, Event::Progress { .. }) {
                    stop.store(true, Ordering::Relaxed);
                }
                events.push(event);
            },
        );
        fs::remove_dir(dir).unwrap();
        assert!(matches!(
            events.as_slice(),
            [
                Event::Started(0),
                Event::Progress { drive: 0, .. },
                Event::Finished { cancelled: true }
            ]
        ));
    }
}
