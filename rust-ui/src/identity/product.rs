//! Product names are local display metadata, never sent in evidence cards.
//! These optional probes run after capacity is ready, on the scan worker.
use super::{Entry, Facts, Index, Kind, Role};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, Prefix},
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    },
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
    },
};
use windows_sys::w;

const MAX_PROBES: usize = 32;
const MAX_FOLDERS: usize = 48;
const MAX_ITEMS: usize = 192;
const BUDGET: Duration = Duration::from_millis(150);
const SKIP: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

/// None marks an ambiguous installation root shared by different products.
#[derive(Default)]
struct Catalog(HashMap<String, Option<Registration>>);

#[derive(PartialEq, Eq)]
struct Registration {
    label: String,
    // For a DisplayIcon fallback, require this specific executable to be the
    // only principal program found by the existing bounded directory survey.
    icon_exe: Option<String>,
}

// Parse only a local executable path, optionally quoted and followed by an
// icon resource index. Never expand variables, interpret commands, or use
// this registry string as an argument to a filesystem API.
fn icon_program(text: &str) -> Option<(&Path, &str)> {
    let text = text.trim();
    let text = match text.rsplit_once(',') {
        Some((path, index)) if index.trim().parse::<i32>().is_ok() => path.trim_end(),
        _ => text,
    };
    let text = if let Some(path) = text.strip_prefix('"') {
        path.strip_suffix('"')?
    } else {
        text
    };
    if text.contains(['"', '%', '*', '?', '|', '<', '>'])
        || text.chars().any(char::is_control)
        || text.get(2..)?.contains(':')
    {
        return None;
    }
    let path = Path::new(text);
    let dir = path.parent()?;
    let exe = path.file_name()?.to_str()?;
    let stem = path.file_stem()?;
    if !path.extension()?.eq_ignore_ascii_case("exe")
        || helper(stem)
        || stem.to_str()?.to_ascii_lowercase().ends_with("service")
        || [
            "msiexec",
            "rundll32",
            "cmd",
            "explorer",
            "powershell",
            "pwsh",
            "regsvr32",
            "wscript",
            "cscript",
            "java",
            "javaw",
            "dotnet",
        ]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
    {
        return None;
    }
    if dir.components().any(|part| matches!(part, Component::Normal(name) if ["windows", "system32", "syswow64", "common files", "winsxs", "package cache"].iter().any(|s|name.eq_ignore_ascii_case(s))))
        || ["program files", "program files (x86)", "users", "programdata", "desktop", "downloads", "下载", "temp", "shared", "bin"].iter().any(|s|dir.file_name().is_some_and(|name|name.eq_ignore_ascii_case(s))) {
        return None;
    }
    local_key(dir)?;
    Some((dir, exe))
}

fn local_key(path: &Path) -> Option<String> {
    let mut components = path.components();
    let Component::Prefix(prefix) = components.next()? else {
        return None;
    };
    let Prefix::Disk(_) = prefix.kind() else {
        return None;
    };
    if components.next()? != Component::RootDir
        || path.file_name().is_none()
        || !components.all(|p| matches!(p, Component::Normal(_)))
    {
        return None;
    }
    Some(
        path.to_str()?
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase(),
    )
}

fn clean(text: &str) -> Option<&str> {
    let text = text.trim();
    ((2..=72).contains(&text.chars().count())
        && !text.contains(['/', '\\', ':', '@', '\u{202e}', '\u{202d}'])
        && !text.chars().any(char::is_control)
        && text.chars().any(char::is_alphabetic)
        && !matches!(
            text.to_ascii_lowercase().as_str(),
            "application"
                | "setup"
                | "installer"
                | "electron"
                | "launcher"
                | "updater"
                | "microsoft® windows® operating system"
                | "product name"
                | "unknown"
                | "default company"
        ))
    .then_some(text)
}

fn title(product: &str, publisher: Option<&str>) -> Option<String> {
    let name = clean(product)?;
    let mut label = name.to_owned();
    if let Some(company) = publisher.and_then(clean)
        && !name.to_lowercase().contains(&company.to_lowercase())
        && !company.to_lowercase().contains(&name.to_lowercase())
        && name.chars().count() + company.chars().count() <= 42
    {
        label.push_str(" · ");
        label.push_str(company);
    }
    Some(label)
}

impl Catalog {
    fn insert(&mut self, path: &Path, product: &str, publisher: Option<&str>, icon: Option<&str>) {
        let (Some(key), Some(label)) = (local_key(path), title(product, publisher)) else {
            return;
        };
        let registration = Registration {
            label,
            icon_exe: icon.map(str::to_lowercase),
        };
        self.0
            .entry(key)
            .and_modify(|slot| {
                let Some(previous) = slot.as_mut() else {
                    return;
                };
                if previous.label.eq_ignore_ascii_case(&registration.label)
                    && (previous.icon_exe.is_none() || registration.icon_exe.is_none())
                {
                    previous.icon_exe = None;
                } else if *previous != registration {
                    *slot = None;
                }
            })
            .or_insert(Some(registration));
    }

    fn cached(stop: &AtomicBool) -> Option<Arc<Self>> {
        static CACHE: Mutex<Option<(Instant, Arc<Catalog>)>> = Mutex::new(None);
        // A concurrent volume scan can fall back to file resources rather
        // than queuing behind a registry refresh.
        let mut slot = CACHE.try_lock().ok()?;
        if let Some((stamp, apps)) = slot.as_ref()
            && stamp.elapsed() < Duration::from_secs(180)
        {
            return Some(apps.clone());
        }
        let mut catalog = Catalog::default();
        let start = Instant::now();
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                let mut key = null_mut();
                // SAFETY: predefined local hive, constant terminated subkey and valid output.
                if unsafe {
                    RegOpenKeyExW(
                        hive,
                        w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
                        0,
                        KEY_READ | view,
                        &mut key,
                    )
                } != 0
                {
                    continue;
                }
                let key = Key(key);
                for i in 0..2048 {
                    if stop.load(Ordering::Relaxed) || start.elapsed() > Duration::from_millis(70) {
                        return None;
                    }
                    let mut subkey = [0u16; 256];
                    let mut len = subkey.len() as u32;
                    // SAFETY: len is capacity in UTF-16 units, optional outputs are null.
                    if unsafe {
                        RegEnumKeyExW(
                            key.0,
                            i,
                            subkey.as_mut_ptr(),
                            &mut len,
                            null(),
                            null_mut(),
                            null_mut(),
                            null_mut(),
                        )
                    } != 0
                    {
                        break;
                    }
                    let read = |field| key.string(&subkey, field);
                    let location = read(w!("InstallLocation"));
                    let display_icon;
                    let (dir, icon) = match location.as_deref().map(str::trim) {
                        Some(location) if !location.is_empty() => {
                            (Path::new(location.trim_matches('"')), None)
                        }
                        _ => {
                            display_icon = read(w!("DisplayIcon"));
                            let Some((dir, exe)) = display_icon.as_deref().and_then(icon_program)
                            else {
                                continue;
                            };
                            (dir, Some(exe))
                        }
                    };
                    if let Some(name) = read(w!("DisplayName")) {
                        catalog.insert(dir, &name, read(w!("Publisher")).as_deref(), icon);
                    }
                }
            }
        }
        let result = Arc::new(catalog);
        *slot = Some((Instant::now(), result.clone()));
        Some(result)
    }
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: each opened handle has one owner.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
impl Key {
    fn string(&self, subkey: &[u16; 256], field: *const u16) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        // SAFETY: subkey comes from RegEnumKeyExW, field is a w! literal and
        // the output capacity is expressed in bytes. Only REG_SZ is accepted.
        if unsafe {
            RegGetValueW(
                self.0,
                subkey.as_ptr(),
                field,
                RRF_RT_REG_SZ,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        } != 0
        {
            return None;
        }
        let n = buffer.iter().position(|&v| v == 0)?;
        String::from_utf16(&buffer[..n]).ok()
    }
}

/// VerQueryValueW returns pointers into the version block. Validate offsets
/// against its allocation before reading untrusted translation/string lengths.
fn query<'a>(block: &'a [u32], field: &str, text: bool) -> Option<&'a [u8]> {
    let key: Vec<_> = field.encode_utf16().chain([0]).collect();
    let mut ptr = null_mut();
    let mut len = 0;
    // SAFETY: aligned block returned by GetFileVersionInfoW and a terminated key.
    if unsafe { VerQueryValueW(block.as_ptr().cast(), key.as_ptr(), &mut ptr, &mut len) } == 0 {
        return None;
    }
    let offset = (ptr as usize).checked_sub(block.as_ptr() as usize)?;
    let bytes = (len as usize).checked_mul(if text { 2 } else { 1 })?;
    // SAFETY: a u32 slice can be viewed as initialized bytes for its own lifetime.
    let backing = unsafe {
        std::slice::from_raw_parts(block.as_ptr().cast::<u8>(), std::mem::size_of_val(block))
    };
    backing.get(offset..offset.checked_add(bytes)?)
}
fn version_title(path: &Path) -> Option<String> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: absolute, NUL-terminated local path. Version APIs inspect resources only.
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), null_mut()) };
    if !(1..=512 * 1024).contains(&size) {
        return None;
    }
    let mut block = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: block is aligned and has at least size writable bytes.
    if unsafe { GetFileVersionInfoW(wide.as_ptr(), 0, size, block.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let translations = query(&block, r"\VarFileInfo\Translation", false).unwrap_or_default();
    let languages = translations.as_chunks::<4>().0.iter().take(4).map(|p| {
        (
            u16::from_le_bytes([p[0], p[1]]),
            u16::from_le_bytes([p[2], p[3]]),
        )
    });
    for (lang, code) in languages.chain([(0x0409, 1200), (0x0409, 1252), (0x0804, 1200)]) {
        let read = |name: &str| {
            let data = query(
                &block,
                &format!(r"\StringFileInfo\{lang:04x}{code:04x}\{name}"),
                true,
            )?;
            if data.len() > 512 {
                return None;
            }
            let raw: Vec<_> = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .take_while(|&x| x != 0)
                .collect();
            String::from_utf16(&raw).ok()
        };
        let product = read("ProductName");
        let description = read("FileDescription");
        let publisher = read("CompanyName");
        if let Some(name) = product
            .as_deref()
            .and_then(clean)
            .or_else(|| description.as_deref().and_then(clean))
        {
            return title(name, publisher.as_deref());
        }
    }
    None
}

fn helper(stem: &OsStr) -> bool {
    let name = stem.to_string_lossy().to_ascii_lowercase();
    [
        "unins", "setup", "install", "update", "crash", "helper", "redist", "reporter", "elevate",
        "卸载", "安装",
    ]
    .iter()
    .any(|p| name.contains(p))
}

// An installer may be the whole point of an archive directory, but should
// never stand in for another program in a populated application folder.
fn sole_installer(stem: &OsStr, counts: (u16, u16)) -> bool {
    if counts != (1, 0) {
        return false;
    }
    let lower = stem.to_string_lossy().to_ascii_lowercase();
    !lower.contains("unins")
        && !lower.contains("卸载")
        && (lower.ends_with("installer") || lower.ends_with("setup") || lower.ends_with("安装包"))
}

fn paired_service(file: &Path, files: &[std::path::PathBuf]) -> bool {
    let Some(stem) = file.file_stem().and_then(OsStr::to_str) else {
        return false;
    };
    stem.to_ascii_lowercase()
        .strip_suffix("service")
        .is_some_and(|main| {
            !main.is_empty()
                && files.iter().any(|sibling| {
                    sibling
                        .file_stem()
                        .is_some_and(|name| name.eq_ignore_ascii_case(main))
                })
        })
}

impl Registration {
    fn matches_program(&self, files: &[std::path::PathBuf]) -> bool {
        let mut main = files.iter().filter(|file| !paired_service(file, files));
        let Some(expected) = self.icon_exe.as_deref() else {
            return false;
        };
        main.next()
            .and_then(|f| f.file_name()?.to_str())
            .is_some_and(|name| name.to_lowercase() == expected)
            && main.next().is_none()
    }
}

fn safe_dir(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return false;
    };
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: a terminated drive root.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3) {
        return false;
    }
    let mut current = std::path::PathBuf::new();
    for part in path.components() {
        current.push(part);
        if let Component::Normal(_) = part
            && !fs::symlink_metadata(&current)
                .is_ok_and(|m| m.is_dir() && m.file_attributes() & SKIP == 0)
        {
            return false;
        }
    }
    true
}

pub(crate) struct Resolver<'a> {
    stop: &'a AtomicBool,
    catalog: Option<Arc<Catalog>>,
    used: Duration,
    folders: usize,
    probes: usize,
}
impl<'a> Resolver<'a> {
    pub(crate) fn new(stop: &'a AtomicBool) -> Self {
        Self {
            stop,
            catalog: None,
            used: Duration::ZERO,
            folders: 0,
            probes: 0,
        }
    }
    pub(crate) fn refine(
        &mut self,
        entry: &Entry,
        facts: Facts,
        index: &Index,
        role: Role,
    ) -> Role {
        if !entry.complete
            || !matches!(role, Role::Application | Role::Programs)
            || !(matches!(entry.kind, Kind::Apps | Kind::Other)
                || super::context::legacy_app(entry, facts, index))
            || self.folders >= MAX_FOLDERS
            || self.used >= BUDGET
            || self.stop.load(Ordering::Relaxed)
        {
            return role;
        }
        let start = Instant::now();
        self.folders += 1;
        if self.folders == 1 {
            self.catalog = Catalog::cached(self.stop);
        }
        let result = self.resolve(entry, facts, index, start);
        self.used += start.elapsed();
        result.map_or(role, |name| Role::Product(name.into_boxed_str()))
    }
    fn resolve(
        &mut self,
        entry: &Entry,
        facts: Facts,
        index: &Index,
        start: Instant,
    ) -> Option<String> {
        let mut path = entry.path.clone();
        let mut summary = facts;
        // Only a single, dominant child can represent a thin version wrapper.
        if !facts.executable() {
            let (files, dirs) = facts.direct_counts();
            if files > 2 || dirs > 3 {
                return None;
            }
            let (child, total) = {
                let mut children = index
                    .children_of(&path)
                    .take(4)
                    .filter(|(_, t)| t.facts.executable());
                let (part, total) = children.next()?;
                if children.next().is_some()
                    || total.skipped != 0
                    || total.bytes < entry.size.saturating_sub(entry.size / 10)
                {
                    return None;
                }
                (path.join(part), total)
            };
            path = child;
            summary = total.facts;
        }
        if summary.has_sources() || summary.file_mix().iter().any(|&n| n > 4) {
            return None;
        }
        let key = local_key(&path)?;
        if !safe_dir(&path)
            || self.stop.load(Ordering::Relaxed)
            || self.used + start.elapsed() >= BUDGET
        {
            return None;
        }
        let icon = match self.catalog.as_ref().and_then(|apps| apps.0.get(&key)) {
            Some(None) => return None, // ambiguous even if only one executable remains
            Some(Some(reg)) if reg.icon_exe.is_none() => return Some(reg.label.clone()),
            Some(Some(reg)) => Some(reg),
            None => None,
        };
        let (files, folders) = summary.direct_counts();
        if (self.probes >= MAX_PROBES && icon.is_none())
            || usize::from(files) + usize::from(folders) > MAX_ITEMS
        {
            return None;
        }
        // A loose executable alongside unrelated media is not proof that
        // this is the application's own directory. Installation records or
        // a matching runtime are stronger signals in this case.
        if !summary.software() && (summary.file_mix().iter().any(|&n| n != 0) || folders > 4) {
            return None;
        }
        let mut programs = Vec::new();
        for (i, item) in fs::read_dir(&path).ok()?.enumerate() {
            if i >= MAX_ITEMS
                || self.stop.load(Ordering::Relaxed)
                || self.used + start.elapsed() >= BUDGET
            {
                return None;
            }
            let item = item.ok()?;
            let file = item.path();
            if !file
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
                || (helper(file.file_stem()?)
                    && !sole_installer(file.file_stem()?, (files, folders)))
            {
                continue;
            }
            let meta = item.metadata().ok()?;
            if !meta.is_file() || meta.file_attributes() & SKIP != 0 || programs.len() >= 3 {
                return None;
            }
            programs.push(file);
        }
        if let Some(reg) = icon
            && summary.software()
            && reg.matches_program(&programs)
        {
            return Some(reg.label.clone());
        }
        let mut result: Option<String> = None;
        for file in programs
            .iter()
            .filter(|file| !paired_service(file, &programs))
        {
            if self.probes >= MAX_PROBES
                || self.stop.load(Ordering::Relaxed)
                || self.used + start.elapsed() >= BUDGET
            {
                return None;
            }
            self.probes += 1;
            let mut name = version_title(file)?;
            if sole_installer(file.file_stem()?, (files, folders)) {
                name = crate::tr!("{} 安装包", name);
            }
            if result.as_ref().is_some_and(|prior| *prior != name) {
                return None;
            }
            result = Some(name);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Advice, page::Page, scan::Update};

    #[test]
    fn main_program_can_have_a_companion_service_but_not_an_unrelated_product() {
        let files: Vec<_> = ["viewer.exe", "ViewerService.exe", "OtherService.exe"]
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect();
        assert!(paired_service(&files[1], &files));
        assert!(!paired_service(&files[2], &files));
        assert!(sole_installer(OsStr::new("ViewerInstaller"), (1, 0)));
        assert!(!sole_installer(OsStr::new("ViewerInstaller"), (2, 0)));
        assert!(!sole_installer(OsStr::new("ViewerUninstaller"), (1, 0)));
    }
    #[test]
    fn local_registration_requires_exact_unambiguous_install_root() {
        let mut catalog = Catalog::default();
        let root = Path::new(r"Q:\Suite\Notes");
        catalog.insert(root, "Notes Editor", Some("Studio"), None);
        let key = local_key(Path::new("q:/suite/notes/")).unwrap();
        assert_eq!(
            catalog.0[&key].as_ref().map(|r| r.label.as_str()),
            Some("Notes Editor · Studio")
        );
        assert!(
            !catalog
                .0
                .contains_key(&local_key(&root.join("archive")).unwrap())
        );
        catalog.insert(root, "Second Tool", None, None);
        assert!(catalog.0[&key].is_none());
        for path in [
            r"\\server\share\Notes",
            r"Q:\",
            r"Q:\Suite\..\Notes",
            r"relative",
        ] {
            assert!(local_key(Path::new(path)).is_none());
        }
        assert!(title("setup", None).is_none());
        assert!(title("editor\nbackup", None).is_none());
        assert!(helper(OsStr::new("Unins001")));
    }
    #[test]
    fn icon_fallback_requires_one_matching_local_main_program() {
        let (root, exe) = icon_program(r#""Q:\Tools\Desk, Pro\Editor.EXE",-7"#).unwrap();
        assert_eq!(root, Path::new(r"Q:\Tools\Desk, Pro"));
        let mut catalog = Catalog::default();
        catalog.insert(root, "Desk Editor", None, Some(exe));
        let key = local_key(root).unwrap();
        let registration = catalog.0[&key].as_ref().unwrap();
        assert!(registration.matches_program(&["editor.exe".into(), "EditorService.exe".into()]));
        assert!(!registration.matches_program(&["unrelated.exe".into()]));
        assert!(!registration.matches_program(&["editor.exe".into(), "viewer.exe".into()]));
        assert!(!registration.matches_program(&[]));
        catalog.insert(root, "Second Product", None, None);
        assert!(catalog.0[&key].is_none());
    }
    #[test]
    fn icon_locations_exclude_shared_resources_and_non_application_targets() {
        for text in [
            r"Q:\Windows\System32\host.exe,0",
            r"Q:\Apps\Common Files\shared.exe",
            r"Q:\Apps\unins000.exe",
            r"Q:\Apps\Setup.exe",
            r"Q:\Apps\EditorService.exe",
            r"Q:\Apps\app.exe --start",
            r"Q:\Apps\app.dll,1",
            r"Q:\Apps\a.exe,foo",
            r"Q:\Apps\app.exe:stream.exe",
            r"Q:\Apps\..\Tool.exe",
            r"\\host\folder\app.exe",
            r"%TEMP%\app.exe",
            r"app.exe",
            r"Q:\app.exe",
        ] {
            assert!(icon_program(text).is_none(), "{text}");
        }
    }
    #[test]
    fn product_identity_is_local_only_and_does_not_relax_protection() {
        let mut page = Page::new(r"Q:\".into());
        let path = page.path.join("example");
        let item = Entry {
            path: path.clone(),
            name: "example".into(),
            is_dir: true,
            size: 1024,
            complete: true,
            modified: None,
            kind: Kind::Other,
            advice: Advice::Review,
        };
        let mut facts = Facts::default();
        for file in ["editor.exe", "engine.dll"] {
            facts.observe(file.as_ref(), false, None);
        }
        facts.observe(".ssh".as_ref(), true, None);
        page.apply(Update::Listed(vec![item.clone()]));
        page.apply(Update::Identities(vec![(
            path.clone(),
            Role::Product("Editor".into()),
        )]));
        page.apply(Update::Insights(vec![(item, facts)]));
        page.apply(Update::Done);
        assert_eq!(page.entries[0].advice, Advice::Protected);
        assert_eq!(page.purpose(0).unwrap().0, "Editor");
        assert!(page.manual_paths().any(|p| p == &path));
        assert!(page.recognition_items(10).is_empty());
    }
}
