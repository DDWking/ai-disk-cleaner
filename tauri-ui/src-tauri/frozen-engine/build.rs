//! Materialize B from the local object database. No branch resolution, checkout,
//! worktree sources, network fetch, or second copy of the engine at runtime.
use std::{env, fs, io::Write, path::PathBuf, process::Command};

const BASE: &str = "a408a0582b7f3a295522d1227a246477e4172cac";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/bridge.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let archive = out.join("engine.tar");
    let status = Command::new("git")
        .current_dir("../../..") // git archive otherwise filters by the caller's subdirectory
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["--no-replace-objects", "archive", "--format=tar", "-o"])
        .arg(&archive)
        .arg(format!("{BASE}:rust-ui/src"))
        .status()
        .expect("Git is required for the frozen scan engine");
    assert!(
        status.success(),
        "missing frozen engine {BASE}; refusing worktree fallback"
    );
    let status = Command::new("tar")
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&out)
        .status()
        .expect("tar is required for the frozen scan engine");
    assert!(status.success(), "failed to extract engine {BASE}");
    fs::remove_file(archive).unwrap();

    // include! cannot export a macro referenced via $crate on newer compilers.
    // Keep the B i18n.rs:122–130 body intact and re-export it only inside this crate.
    let lang = out.join("i18n.rs");
    let code = fs::read_to_string(&lang).unwrap().replace("#[macro_export]", "");
    fs::write(lang, format!("{code}\npub(crate) use tr;\n")).unwrap();

    // B mft/mod.rs:236–277 and scan.rs:45–60,726–733. Expose the existing
    // record counters through Stats, without depending on W's Update::Work.
    // Count of live objects (Progress) is distinct from records read (number).
    let mft = out.join("mft/mod.rs");
    let code = fs::read_to_string(&mft)
        .unwrap()
        .replace(
            "progress: impl FnMut(u64)",
            "progress: impl FnMut(u64, u64, u64)",
        )
        .replace(
            "progress(count);",
            "progress(count, number, number + len / size as u64);",
        );
    fs::write(mft, code).unwrap();
    let scan = out.join("scan.rs");
    let code = fs::read_to_string(&scan)
        .unwrap()
        .replace(
            "pub mft_elapsed: Duration,",
            "pub mft_elapsed: Duration, pub mft_records: Option<(u64, u64)>,",
        )
        .replace(
            "mft_orphans, |count| {",
            "mft_orphans, |count, done, total| { stats.mft_records = Some((done, total));",
        );
    fs::write(scan, code).unwrap();

    // Append the adapter module and two re-exports to the generated B sources.
    // All private functions, including Privacy::name and identity::primary, remain B's.
    for (file, addition) in [
        (
            "ai/evidence/indexed.rs",
            "pub mod bridge { include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/bridge.rs\")); }",
        ),
        ("ai/evidence.rs", "pub use indexed::bridge;"),
        ("ai.rs", "pub use evidence::bridge;"),
    ] {
        let mut source = fs::OpenOptions::new()
            .append(true)
            .open(out.join(file))
            .unwrap();
        writeln!(source, "\n{addition}").unwrap();
    }
}
