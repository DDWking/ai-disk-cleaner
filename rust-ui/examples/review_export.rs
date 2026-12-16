//! Explicit local metadata export. No browsing history, AI, deletion or elevation.
use dashao_huo::{
    keep::KeepList,
    legacy::{Labels, Source},
    model::Advice,
    page::{Filter, Page, Status},
    scan::{self, Index, Update},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    os::windows::fs::MetadataExt,
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

fn key(path: &Path) -> String {
    let text = path.to_str().expect("unsupported path");
    let normalized = text
        .strip_prefix(r"\\?\")
        .unwrap_or(text)
        .trim_end_matches('\\')
        .to_lowercase();
    format!("{:x}", Sha256::digest(normalized.as_bytes()))[..32].to_owned()
}

fn scan_page(
    path: &Path,
    keep: &KeepList,
    cached: Option<Arc<Index>>,
) -> (Page, Option<Arc<Index>>) {
    let mut page = Page::new(path.into());
    let mut index = None;
    scan::scan_indexed(path, &AtomicBool::new(false), cached, |msg| {
        if let Update::Indexed(ref ix) = msg {
            index = Some(ix.clone());
        }
        if matches!(msg, Update::Done) {
            page.apply_with_keep(Update::Legacy(Labels::load(path)), keep);
        }
        page.apply_with_keep(msg, keep);
    });
    page.finish_batch();
    (page, index)
}

fn export(page: &mut Page, keep: &KeepList, file: &mut impl Write) {
    assert!(page.status == Status::Ready);
    let scope = if page.path.parent().is_none() {
        "root"
    } else {
        "subdir"
    };
    let mut visible = vec![false; page.entries.len()];
    for advice in [Advice::Clean, Advice::Suggested] {
        page.filter = Filter::Advice(advice);
        page.rebuild();
        for &i in &page.visible {
            visible[i] = true;
        }
    }
    for (i, e) in page.entries.iter().enumerate() {
        let (text, source) = if page.python_env_owner(i).is_some() {
            ("Python 虚拟环境", "local")
        } else if let Some((label, origin)) = page.purpose(i) {
            if origin == Source::Ai.label() {
                (label, "legacy_ai")
            } else if origin == Source::User.label() || origin == Source::Category.label() {
                ("", "other")
            } else {
                (label, "local")
            }
        } else {
            ("", "unknown")
        };
        let text = text.to_lowercase();
        let words: Vec<_> = include_str!("../../testing/ai/vocabulary.txt")
            .split_whitespace()
            .filter(|w| text.contains(w))
            .collect();
        let up: Vec<_> = e.path.ancestors().skip(1).map(key).collect();
        let row = json!({"id":key(&e.path), "up":up, "scope":scope, "visible":visible[i],
            "complete":e.complete, "bytes":e.size, "is_dir":e.is_dir, "advice":format!("{:?}",e.advice).to_lowercase(),
            "keep":keep.covers(&e.path), "words":words, "source":source});
        writeln!(file, "{row}").unwrap();
    }
}

fn main() {
    let name = std::env::args()
        .nth(1)
        .expect("specify a reference snapshot name");
    assert!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    let out = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dist/test-center")
        .join(name);
    let reference: Value =
        serde_json::from_slice(&fs::read(out.join("reference.json")).unwrap()).unwrap();
    let drives = reference["stats"].as_object().unwrap();
    assert!(!drives.is_empty() && !out.join("app.jsonl").exists());
    let keep = KeepList::load().expect("keep list unavailable");
    let mut file = BufWriter::new(File::create_new(out.join("app.part")).unwrap());
    for drive in drives.keys() {
        assert!(drive.len() == 1 && drive.as_bytes()[0].is_ascii_uppercase());
        let volume = format!("{drive}:\\");
        let wide: Vec<_> = volume.encode_utf16().chain([0]).collect();
        // SAFETY: the local volume is NUL-terminated for the synchronous call.
        assert_eq!(
            unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(wide.as_ptr()) },
            3
        );
        let root = Path::new(&volume);
        let (mut page, index) = scan_page(root, &keep, None);
        export(&mut page, &keep, &mut file);
        let Some(index) = index else { continue };
        let mut dirs: Vec<_> = page
            .entries
            .iter()
            .take(page.direct_count())
            .filter(|e| {
                e.is_dir
                    && e.size > 0
                    && !e.name.starts_with('$')
                    && !e.name.eq_ignore_ascii_case("System Volume Information")
            })
            .map(|e| e.path.clone())
            .collect();
        for var in ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "TEMP"] {
            if let Some(s) = std::env::var_os(var) {
                let dir = std::path::PathBuf::from(s);
                if dir.starts_with(root)
                    && !dir
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    if var == "USERPROFILE" {
                        dirs.push(dir.join("Downloads"));
                    }
                    dirs.push(dir);
                }
            }
        }
        dirs.sort();
        dirs.dedup();
        for dir in dirs {
            if !dir.ancestors().all(|p| {
                fs::symlink_metadata(p)
                    .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x441400 == 0)
            }) {
                continue;
            }
            let (mut child, _) = scan_page(&dir, &keep, Some(index.clone()));
            if child.status == Status::Ready {
                export(&mut child, &keep, &mut file);
            }
        }
    }
    file.flush().unwrap();
    drop(file);
    fs::rename(out.join("app.part"), out.join("app.jsonl")).unwrap();
}
