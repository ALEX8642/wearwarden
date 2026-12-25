use crate::sample::AppKey;
use serde::{Deserialize, Serialize};

const EXTENSIONS: [&str; 9] = ["json", "db", "sqlite", "log", "tmp", "dat", "bin", "xml", "etl"];

/// Everything that is ever shared about an app. Nothing else leaves the machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub program: String,
    pub publisher: String,
    pub version: String,
    pub typical_day: u64,
    pub busy_day: u64,
    pub locations: Vec<String>,
    pub rewrite_ratio: u32,
}

/// Rebuild a path from allowed parts only. `known` maps real folders to tokens;
/// `allowed` holds folder names that are safe to show (vendor and product).
pub fn scrub_path(path: &str, known: &[(String, &'static str)], allowed: &[String]) -> String {
    let parts: Vec<&str> = path.split('\\').collect();
    let root = known
        .iter()
        .filter_map(|(folder, token)| {
            let folder: Vec<&str> = folder.split('\\').collect();
            let inside = parts.len() > folder.len()
                && folder
                    .iter()
                    .zip(&parts)
                    .all(|(a, b)| a.to_lowercase() == b.to_lowercase());
            inside.then_some((folder.len(), *token))
        })
        .max_by_key(|(len, _)| *len);
    let (skip, mut out) = match root {
        Some((len, token)) => (len, vec![token.to_string()]),
        None => (0, vec!["*".to_string()]),
    };
    let (file, folders) = parts[skip..].split_last().expect("split always yields a part");
    if root.is_some() {
        for folder in folders {
            match allowed.iter().find(|a| a.to_lowercase() == folder.to_lowercase()) {
                Some(name) => out.push(name.clone()),
                // Collapse runs so the folder depth is not revealed.
                None if out.last().is_some_and(|l| l == "*") => {}
                None => out.push("*".into()),
            }
        }
    }
    let extension = file.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    out.push(
        match extension.filter(|e| EXTENSIONS.contains(&e.as_str()) || e == "cache") {
            Some(e) => format!("*.{e}"),
            None => "*".into(),
        },
    );
    out.join("\\")
}

/// Round up to 1, 2 or 5 times a power of ten.
pub fn bucket(n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    let mut scale = 1u64;
    loop {
        for step in [1, 2, 5] {
            let candidate = scale.saturating_mul(step);
            if candidate >= n {
                return candidate;
            }
        }
        scale = scale.saturating_mul(10);
    }
}

/// The exact text a user is shown and may submit. Unsigned apps are never shared.
/// `signature.locations` must already have been through `scrub_path`.
pub fn share_text(app: &AppKey, mut signature: Signature) -> Option<String> {
    signature.publisher = app.publisher.clone()?;
    signature.program = app.program.clone();
    signature.typical_day = bucket(signature.typical_day);
    signature.busy_day = bucket(signature.busy_day);
    signature.rewrite_ratio = u32::try_from(bucket(signature.rewrite_ratio.into())).unwrap_or(u32::MAX);
    serde_json::to_string_pretty(&signature).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(publisher: Option<&str>) -> AppKey {
        AppKey {
            publisher: publisher.map(Into::into),
            program: "a.exe".into(),
        }
    }
    fn sig() -> Signature {
        Signature {
            program: "a.exe".into(),
            publisher: "Acme".into(),
            version: "1.0".into(),
            typical_day: 31,
            busy_day: 101,
            locations: vec![],
            rewrite_ratio: 23,
        }
    }

    #[test]
    fn keeps_only_allowed_parts() {
        let known = vec![(r"C:\Users\jsmith\AppData\Local".to_string(), "%LOCALAPPDATA%")];
        let path = r"C:\Users\jsmith\AppData\Local\Acme\Secret Project\x\jsmith-notes.json";
        assert_eq!(
            scrub_path(path, &known, &["Acme".into()]),
            r"%LOCALAPPDATA%\Acme\*\*.json"
        );
    }
    #[test]
    fn unknown_root_and_extension_reveal_nothing() {
        assert_eq!(scrub_path(r"\\nas\jsmith\taxes.pdf", &[], &[]), r"*\*");
    }
    #[test]
    fn a_sibling_of_a_known_folder_is_not_inside_it() {
        let known = vec![(r"C:\Users\js".to_string(), "%USERPROFILE%")];
        assert_eq!(scrub_path(r"C:\Users\jsmith\a.log", &known, &[]), r"*\*.log");
    }
    #[test]
    fn unsigned_app_cannot_be_shared() {
        assert!(share_text(&app(None), sig()).is_none());
    }
    #[test]
    fn shared_numbers_are_bucketed() {
        let text = share_text(&app(Some("Acme")), sig()).unwrap();
        let sent: Signature = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (sent.typical_day, sent.busy_day, sent.rewrite_ratio),
            (50, 200, 50)
        );
    }
    #[test]
    fn buckets() {
        assert_eq!(
            (bucket(0), bucket(31), bucket(100), bucket(101)),
            (0, 50, 100, 200)
        );
    }
}
