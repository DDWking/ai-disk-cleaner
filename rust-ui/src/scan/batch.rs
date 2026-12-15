//! Drive-root fallback: fan out directory reads but keep a single owner of
//! the index and totals. No file names or handles survive a directory read.
use super::*;
#[cfg(windows)]
mod native;
use std::{
    ffi::OsString,
    path::PathBuf,
    sync::{Mutex, mpsc},
    thread,
};

const MAX_WORKERS: usize = 6;
/// Background snapshot refreshes use a smaller pool so interactive browsing
/// and cleanup keep CPU and disk bandwidth while totals are refreshed.
const BACKGROUND_WORKERS: usize = 2;
const MAX_QUEUE: usize = 2048;
type Job = (usize, PathBuf, Option<usize>);

struct Pending {
    parent: Option<usize>,
    index: Option<usize>,
    row: usize,
    left: usize,
    total: Total,
}

enum ResultPart {
    Children(Job, Vec<(OsString, u64)>),
    Progress(u64),
    Complete(usize, Total, u64, Diagnostics),
}

fn read(job: &Job, stop: &AtomicBool, tx: &mpsc::SyncSender<ResultPart>) {
    if stop.load(Ordering::Relaxed) {
        return;
    }
    let mut sum = Total::default();
    let mut visited = 0;
    let mut children = Vec::new();
    let mut diagnostics = Diagnostics::default();
    if let Some(dir) = diagnostics.open(&job.1) {
        for item in dir {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            visited += 1;
            if visited == 4096 {
                if tx.send(ResultPart::Progress(visited)).is_err() {
                    return;
                }
                visited = 0;
            }
            if let Some((item, meta)) = diagnostics.entry(item) {
                let name = item.file_name();
                let modified = meta.modified().ok();
                if meta.is_file() {
                    sum.facts.observe(&name, false, modified);
                    sum.bytes = sum.bytes.saturating_add(meta.len());
                    continue;
                }
                if meta.is_dir() {
                    sum.facts.observe(&name, true, modified);
                    children.push((name, ticks(modified)));
                    if children.len() == 128
                        && tx
                            .send(ResultPart::Children(
                                job.clone(),
                                std::mem::take(&mut children),
                            ))
                            .is_err()
                    {
                        return;
                    }
                    continue;
                }
            }
            sum.skipped += 1;
        }
    } else {
        sum.skipped = 1;
    }
    if !children.is_empty() {
        let _ = tx.send(ResultPart::Children(job.clone(), children));
    }
    let _ = tx.send(ResultPart::Complete(job.0, sum, visited, diagnostics));
}

pub(super) fn measure<F: FnMut(Update)>(
    walker: &mut Walker<'_, F>,
    index: &mut Index,
    work: Vec<Job>,
    background: bool,
) {
    measure_with::<true, _>(walker, index, work, background)
}

fn measure_with<const NATIVE: bool, F: FnMut(Update)>(
    walker: &mut Walker<'_, F>,
    index: &mut Index,
    work: Vec<Job>,
    background: bool,
) {
    let limit = if background {
        BACKGROUND_WORKERS
    } else {
        MAX_WORKERS
    };
    let threads = thread::available_parallelism()
        .map_or(4, usize::from)
        .clamp(2, limit);
    // Only the coordinator sends jobs. It never blocks waiting for a worker
    // to accept more work while a result is waiting to be drained.
    let (issue, jobs) = mpsc::channel::<Job>();
    let jobs = Mutex::new(jobs);
    let (return_part, results) = mpsc::sync_channel(threads * 4);
    let stop = walker.cancel;
    let mut pending = std::collections::HashMap::new();
    let mut unique = 0;
    let mut queue = Vec::new();
    for (row, path, id) in work.into_iter().rev() {
        pending.insert(
            unique,
            Pending {
                parent: None,
                index: id,
                row,
                left: 1,
                total: Total::default(),
            },
        );
        queue.push((unique, path, id));
        unique += 1;
    }
    thread::scope(|scope| {
        for _ in 0..threads {
            let out = return_part.clone();
            let jobs = &jobs;
            scope.spawn(move || {
                #[cfg(windows)]
                let mut reader = native::Reader::new();
                while !stop.load(Ordering::Relaxed) {
                    let next = jobs.lock().unwrap().recv();
                    let Ok(job) = next else {
                        break;
                    };
                    #[cfg(windows)]
                    if NATIVE && reader.read(&job, stop, &out) {
                        continue;
                    }
                    read(&job, stop, &out);
                }
            });
        }
        drop(return_part);
        let mut inflight = 0;
        'dispatch: while !pending.is_empty() && !walker.cancelled() {
            while inflight < threads * 2
                && let Some(job) = queue.pop()
            {
                if issue.send(job).is_err() {
                    break 'dispatch;
                }
                inflight += 1;
            }
            // Cancellation during a read may suppress that job's final result.
            let part = match results.recv_timeout(Duration::from_millis(80)) {
                Ok(p) => p,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if walker.cancelled() {
                break;
            }
            match part {
                ResultPart::Children((parent, path, id), names) => {
                    for (name, modified) in names {
                        if walker.cancelled() {
                            break;
                        }
                        let child = path.join(&name);
                        let key = id.and_then(|id| index.insert(id, name));
                        if let Some(key) = key {
                            index.set_modified(key, modified);
                        }
                        if queue.len() >= MAX_QUEUE {
                            // Bound temporary paths even for very wide trees.
                            let total = walker.measure(
                                &child,
                                index,
                                key,
                                ReusePlan {
                                    cached: None,
                                    incremental: false,
                                    changed_parents: &[],
                                    replaced: &[],
                                },
                            );
                            if let Some(key) = key {
                                index.set(key, total);
                            }
                            pending.get_mut(&parent).unwrap().total.add(total);
                            continue;
                        }
                        let owner = pending.get_mut(&parent).unwrap();
                        owner.left += 1;
                        let row = owner.row;
                        pending.insert(
                            unique,
                            Pending {
                                parent: Some(parent),
                                index: key,
                                row,
                                left: 1,
                                total: Total::default(),
                            },
                        );
                        queue.push((unique, child, key));
                        unique += 1;
                    }
                }
                ResultPart::Progress(count) => walker.visited += count,
                ResultPart::Complete(mut current, mut total, count, diagnostics) => {
                    walker.diagnostics.merge_reader(diagnostics);
                    inflight -= 1;
                    walker.visited += count;
                    walker.skipped = walker.skipped.saturating_add(total.skipped);
                    // Children can complete first. The reader owns the immediate
                    // counts; merge only time/protection from completed children.
                    let node = pending.get_mut(&current).unwrap();
                    std::mem::swap(&mut total.facts, &mut node.total.facts);
                    loop {
                        let node = pending.get_mut(&current).unwrap();
                        node.total.add(total);
                        node.left -= 1;
                        if node.left != 0 {
                            break;
                        }
                        let node = pending.remove(&current).unwrap();
                        total = node.total;
                        if let Some(id) = node.index {
                            index.set(id, total);
                        }
                        if let Some(parent) = node.parent {
                            current = parent;
                        } else {
                            (walker.send)(Update::Size(node.row, total.bytes, total.skipped == 0));
                            break;
                        }
                    }
                }
            }
            if !walker.cancelled() && walker.reported.elapsed() >= Duration::from_millis(80) {
                (walker.send)(Update::Progress(walker.visited, walker.skipped));
                walker.reported = Instant::now();
            }
        }
        // Release both ends before the scope joins blocked senders and readers.
        drop(issue);
        drop(results);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample<const NATIVE: bool>(root: &Path, background: bool) -> (Total, u64, usize, Duration) {
        let started = Instant::now();
        let stop = AtomicBool::new(false);
        let mut result = None;
        let mut walker = Walker {
            cancel: &stop,
            send: |msg| {
                if let Update::Size(_, n, complete) = msg {
                    result = Some((n, complete));
                }
            },
            visited: 0,
            skipped: 0,
            diagnostics: Diagnostics::default(),
            reused: 0,
            reported: started,
        };
        let mut index = Index::new(root);
        measure_with::<NATIVE, _>(
            &mut walker,
            &mut index,
            vec![(0, root.to_owned(), Some(0))],
            background,
        );
        let total = index.get(root).unwrap();
        let visited = walker.visited;
        assert_eq!(walker.skipped, total.skipped);
        assert_eq!(result, Some((total.bytes, total.skipped == 0)));
        (total, visited, index.directories(), started.elapsed())
    }

    #[test]
    #[cfg(windows)]
    fn wide_unicode_and_empty_folders_match_portable_reader() {
        const COUNT: usize = 224;
        let root = std::env::temp_dir().join(format!("wide-batch-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        // Each entry is > 150 bytes, so even an isolated directory needs multiple reads.
        let child = |n| root.join(format!("{}-{n:03}", "测试文件夹📁".repeat(6)));
        for n in 0..COUNT {
            fs::create_dir(child(n)).unwrap();
        }
        let file = child(COUNT - 1).join("嵌套.dll");
        fs::write(&file, b"wide").unwrap();
        let reference = sample::<false>(&root, false);
        let actual = sample::<true>(&root, false);
        let background = sample::<false>(&root, true);
        fs::remove_file(&file).unwrap();
        for n in 0..COUNT {
            fs::remove_dir(child(n)).unwrap();
        }
        fs::remove_dir(&root).unwrap();
        assert_eq!((reference.0.bytes, reference.0.skipped), (4, 0));
        assert_ne!(reference.0.facts, crate::insight::Facts::default());
        let expected = (reference.0, COUNT as u64 + 1, COUNT);
        assert_eq!((reference.0, reference.1, reference.2), expected);
        assert_eq!((actual.0, actual.1, actual.2), expected);
        assert_eq!((background.0, background.1, background.2), expected);
    }

    #[test]
    #[ignore = "manual comparison on the bundled source tree"]
    fn compare_directory_readers() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("vendor");
        let mut times = [Vec::new(), Vec::new()];
        for run in 0..8 {
            let (a, b) = if run % 2 == 0 {
                (sample::<false>(&root, false), sample::<true>(&root, false))
            } else {
                let b = sample::<true>(&root, false);
                (sample::<false>(&root, false), b)
            };
            assert!(a.1 > 0 && a.0.bytes > 0);
            assert_eq!((a.0, a.1, a.2), (b.0, b.1, b.2));
            println!(
                "run={run} items={} dirs={} bytes={} skipped={} std={:?} native={:?}",
                a.1, a.2, a.0.bytes, a.0.skipped, a.3, b.3
            );
            if run != 0 {
                times[0].push(a.3);
                times[1].push(b.3);
            }
        }
        for group in &mut times {
            group.sort_unstable();
        }
        println!("median std={:?} native={:?}", times[0][3], times[1][3]);
    }
    #[test]
    fn cancelling_a_busy_queue_releases_idle_and_sending_workers() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let stop = AtomicBool::new(false);
        let mut sizes = 0;
        let mut walker = Walker {
            cancel: &stop,
            send: |update| {
                if let Update::Size(..) = update {
                    sizes += 1;
                    stop.store(true, Ordering::Relaxed);
                }
            },
            visited: 0,
            skipped: 0,
            diagnostics: Diagnostics::default(),
            reused: 0,
            reported: Instant::now(),
        };
        let jobs = (0..128).map(|row| (row, root.clone(), None)).collect();
        measure(&mut walker, &mut Index::new(&root), jobs, false);
        assert_eq!(sizes, 1);
    }

    #[test]
    fn parallel_totals_include_every_sibling_and_nested_binary() {
        let root = std::env::temp_dir().join(format!("drive-batch-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let folder = root.join("root");
        fs::create_dir(&folder).unwrap();
        const N: u64 = MAX_QUEUE as u64 + 257;
        for n in 0..N {
            let child = folder.join(n.to_string());
            fs::create_dir(&child).unwrap();
            fs::write(child.join("app.dll"), b"abc").unwrap();
        }
        let mut index = Index::new(&root);
        let id = index.insert(0, "root".into()).unwrap();
        let stop = AtomicBool::new(false);
        let mut totals = vec![];
        let mut walker = Walker {
            cancel: &stop,
            send: |msg| {
                if let Update::Size(row, n, done) = msg {
                    totals.push((row, n, done))
                }
            },
            visited: 0,
            skipped: 0,
            diagnostics: Diagnostics::default(),
            reused: 0,
            reported: Instant::now(),
        };
        measure(
            &mut walker,
            &mut index,
            vec![
                (2, folder.clone(), Some(id)),
                (7, root.join("missing"), None),
            ],
            false,
        );
        let counts = (walker.visited, walker.skipped);
        for n in 0..N {
            let child = folder.join(n.to_string());
            fs::remove_file(child.join("app.dll")).unwrap();
            fs::remove_dir(child).unwrap();
        }
        fs::remove_dir(&folder).unwrap();
        fs::remove_dir(&root).unwrap();
        totals.sort_unstable();
        assert_eq!(totals, [(2, 3 * N, true), (7, 0, false)]);
        assert_eq!(counts, (2 * N, 1));
        assert_eq!(index.get(&folder).unwrap().bytes, 3 * N);
        assert_eq!(index.get(&folder.join("139")).unwrap().bytes, 3);
    }
}
