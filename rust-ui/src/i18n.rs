//! Interface language: Chinese source strings are the translation keys and an
//! English dictionary maps them at render time. Library modules and the binary
//! share one process-wide language so a switch takes effect everywhere.
use std::{collections::HashMap, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    Zh,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

// The application stores the language in a process-wide atomic because scan
// workers and background jobs can produce UI strings. Unit tests use a
// thread-local instead, so tests that assert Chinese source text never race
// with a test that switches the interface to English.
#[cfg(not(test))]
static LANG: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    static LANG: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

pub fn lang() -> Lang {
    #[cfg(not(test))]
    let value = LANG.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    let value = LANG.with(std::cell::Cell::get);
    if value == 1 { Lang::En } else { Lang::Zh }
}

pub fn is_en() -> bool {
    lang() == Lang::En
}

pub fn set_lang(lang: Lang) {
    let value = match lang {
        Lang::Zh => 0,
        Lang::En => 1,
    };
    #[cfg(not(test))]
    LANG.store(value, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    LANG.with(|cell| cell.set(value));
}

const EN_FRAGMENTS: [&str; 3] = [
    include_str!("i18n/lib.en.json"),
    include_str!("i18n/ui.en.json"),
    include_str!("i18n/common.en.json"),
];

fn english() -> &'static HashMap<String, String> {
    static DICTIONARY: OnceLock<HashMap<String, String>> = OnceLock::new();
    DICTIONARY.get_or_init(|| {
        let mut table = HashMap::new();
        for fragment in EN_FRAGMENTS {
            let parsed: serde_json::Value = serde_json::from_str(fragment)
                .expect("English translation fragment must be valid JSON");
            for (key, value) in parsed
                .as_object()
                .expect("English translation fragment must be a JSON object")
            {
                if let Some(text) = value.as_str() {
                    table.insert(key.clone(), text.to_owned());
                }
            }
        }
        table
    })
}

/// Translates a Chinese source string for display. Unknown keys fall back to
/// the Chinese source instead of panicking, so a missing entry never breaks a
/// screen.
pub fn t(zh: &'static str) -> &'static str {
    if lang() == Lang::Zh {
        return zh;
    }
    english().get(zh).map_or(zh, String::as_str)
}

/// Translates a template and fills positional `{}` placeholders in order. The
/// English text must keep the same number of placeholders and the same order
/// as the Chinese source because the macro passes arguments positionally.
pub fn tf(template: &'static str, args: &[String]) -> String {
    // Walk the template only: an argument that itself contains "{}" must not
    // swallow the next argument's slot.
    let mut rest = t(template);
    let mut out = String::with_capacity(rest.len());
    let mut args = args.iter();
    while let Some(at) = rest.find("{}") {
        out.push_str(&rest[..at]);
        match args.next() {
            Some(arg) => out.push_str(arg),
            None => out.push_str("{}"),
        }
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

/// Looks up an English entry without consulting the active language. Used by
/// the completeness test and diagnostics.
pub fn english_entry(zh: &str) -> Option<&'static str> {
    english().get(zh).map(String::as_str)
}

/// Source-level translation macro. The first argument is the literal Chinese
/// key used in the dictionary; extra arguments fill `{}` placeholders in order.
#[macro_export]
macro_rules! tr {
    ($zh:literal) => {
        $crate::i18n::t($zh)
    };
    ($zh:literal, $($arg:expr),+ $(,)?) => {
        $crate::i18n::tf($zh, &[$(format!("{}", $arg)),+])
    };
}

/// Collects the literal keys passed to `tr!` across the crate sources. The
/// scanner is intentionally small: every call site starts with `tr!(` and the
/// first token is a plain string literal. It scans every file of the crate,
/// including test modules, so a `tr!` key used only by a test must also have a
/// dictionary entry.
#[cfg(test)]
fn lang_keys_in_sources() -> Vec<String> {
    use std::{collections::BTreeSet, fs, path::Path};

    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut keys = BTreeSet::new();
    for file in files {
        if file.file_name().is_some_and(|name| name == "i18n.rs") {
            continue;
        }
        let Ok(source) = fs::read_to_string(&file) else {
            continue;
        };
        let bytes = source.as_bytes();
        let mut from = 0;
        while let Some(found) = source[from..].find("tr!(") {
            let mut at = from + found + 4;
            from = at;
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            if bytes.get(at) != Some(&b'"') {
                continue;
            }
            at += 1;
            let mut key = String::new();
            let mut chars = source[at..].chars();
            while let Some(ch) = chars.next() {
                match ch {
                    '"' => break,
                    '\\' => {
                        if let Some(next) = chars.next() {
                            key.push(next);
                        }
                    }
                    other => key.push(other),
                }
            }
            if !key.is_empty() {
                keys.insert(key);
            }
        }
    }
    keys.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::{Lang, english, lang, lang_keys_in_sources, set_lang, t, tf};
    use std::sync::Mutex;

    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn translates_and_fills_placeholders() {
        let _guard = LOCK.lock().unwrap();
        set_lang(Lang::En);
        assert_eq!(t("大扫货"), "Dashao Huo");
        assert_eq!(
            tf(
                "当前以{}运行；取消授权后继续以标准权限扫描。",
                &["Administrator".into()]
            ),
            "Running as Administrator. If authorization is cancelled, scanning continues with standard permissions."
        );
        assert_eq!(t("不存在的键"), "不存在的键");
        set_lang(Lang::Zh);
        assert_eq!(t("大扫货"), "大扫货");
        assert_eq!(tf("已选 {} 项", &["3".into()]), "已选 3 项");
        assert_eq!(lang(), Lang::Zh);
    }

    #[test]
    fn argument_text_is_never_treated_as_a_placeholder() {
        let _guard = LOCK.lock().unwrap();
        set_lang(Lang::Zh);
        assert_eq!(
            tf(
                "正在更新 {} · {}/{}",
                &["\\\\server\\x{}y".into(), "1".into(), "2".into()]
            ),
            "正在更新 \\\\server\\x{}y · 1/2"
        );
        assert_eq!(tf("{} 项", &[]), "{} 项");
        set_lang(Lang::Zh);
    }

    #[test]
    fn every_source_key_has_an_english_entry() {
        let _guard = LOCK.lock().unwrap();
        let keys = lang_keys_in_sources();
        assert!(!keys.is_empty(), "expected to discover tr! keys");
        let mut missing: Vec<&String> = keys
            .iter()
            .filter(|key| english().get(key.as_str()).is_none())
            .collect();
        missing.sort();
        assert!(
            missing.is_empty(),
            "missing English translations for {} keys: {missing:?}",
            missing.len()
        );
        let empty: Vec<&String> = keys
            .iter()
            .filter(|key| english().get(key.as_str()).is_some_and(String::is_empty))
            .collect();
        assert!(empty.is_empty(), "empty English translations: {empty:?}");
    }
}
