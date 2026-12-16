use std::{
    env,
    fs::{self, File},
    io,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Own a new, unique directory and record only the paths created by this run.
/// A foreign file left in it will prevent rmdir, never be deleted recursively.
pub struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}
impl Fixture {
    pub fn new() -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = env::temp_dir().join(format!("dsh-disk-qa-{}-{nonce}", std::process::id()));
        fs::create_dir(&root)?;
        let fixture = Self {
            dirs: vec![root.clone()],
            root,
            files: Vec::new(),
        };
        // SAFETY: initialized once before any worker or library call. This
        // example exits after the suite and never writes the user's settings.
        unsafe { env::set_var("DASHAOHUO_CONFIG_DIR", fixture.path("config")) };
        Ok(fixture)
    }
    pub fn path(&self, relative: &str) -> PathBuf {
        assert!(
            Path::new(relative)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        );
        self.root.join(relative)
    }
    pub fn file(&mut self, relative: &str, len: u64) -> io::Result<File> {
        let path = self.path(relative);
        let parent = path.parent().unwrap();
        let missing: Vec<_> = parent
            .ancestors()
            .take_while(|p| !self.dirs.iter().any(|dir| dir == p))
            .collect();
        for dir in missing.into_iter().rev() {
            fs::create_dir(dir)?;
            self.dirs.push(dir.to_owned());
        }
        let file = File::create_new(&path)?;
        self.files.push(path);
        file.set_len(len)?;
        Ok(file)
    }
    pub fn cleanup(&mut self) -> io::Result<()> {
        while let Some(path) = self.files.last() {
            fs::remove_file(path)?;
            self.files.pop();
        }
        while let Some(path) = self.dirs.last() {
            fs::remove_dir(path)?;
            self.dirs.pop();
        }
        Ok(())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}
