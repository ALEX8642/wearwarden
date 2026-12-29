use crate::{
    rules::Community,
    sample::AppKey,
    scrub::Signature,
    window::{pattern, Rewrite},
};
use serde::{Deserialize, Serialize};

const MAX_BYTES: usize = 5_000_000;
const MAX_STRING: usize = 200;
const MAX_TEXT: usize = 400;
/// The only place an explanation may link to.
const LINKS: &str = "https://github.com/ALEX8642/wearwarden/blob/main/";
/// Used until a newer one is downloaded, and by those who never download it.
const SHIPPED: &str = include_str!("../../../index/v2.json");

/// Why a known program writes these files, and what can be done. Only words: an alert still appears,
/// and nothing here changes a program's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Explanation {
    pub publisher: String,
    pub program: String,
    /// File names; numbers in them match any others.
    pub files: Vec<String>,
    pub what: String,
    /// Whether most of the writing looks avoidable, and not a choice with a purpose.
    pub avoidable: bool,
    #[serde(default)]
    pub fix: Option<String>,
    #[serde(default)]
    pub cost: Option<String>,
    pub link: String,
}

impl Explanation {
    fn is_valid(&self) -> bool {
        let names = [&self.publisher, &self.program, &self.link]
            .into_iter()
            .chain(&self.files);
        let texts = [Some(&self.what), self.fix.as_ref(), self.cost.as_ref()];
        let plain = |s: &String, most: usize| s.len() <= most && !s.chars().any(char::is_control);
        names.into_iter().all(|s| plain(s, MAX_STRING))
            && texts.into_iter().flatten().all(|s| plain(s, MAX_TEXT))
            && self.link.starts_with(LINKS)
            && !self.link.contains("..")
    }
}

/// Community signatures. Plain data: it is only ever compared against.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub entries: Vec<Signature>,
    #[serde(default = "shipped_explanations")]
    pub explained: Vec<Explanation>,
}

/// For a list from before there were any, such as a tray of an earlier version sends.
fn shipped_explanations() -> Vec<Explanation> {
    Index::shipped().explained
}

#[derive(Debug)]
pub enum IndexError {
    TooLarge,
    Invalid(String),
}

pub fn parse_index(bytes: &[u8]) -> Result<Index, IndexError> {
    if bytes.len() > MAX_BYTES {
        return Err(IndexError::TooLarge);
    }
    let index: Index = serde_json::from_slice(bytes).map_err(|e| IndexError::Invalid(e.to_string()))?;
    let too_long = index.entries.iter().any(|e| {
        [&e.program, &e.publisher, &e.version]
            .into_iter()
            .chain(&e.locations)
            .any(|s| s.len() > MAX_STRING)
    });
    if too_long {
        return Err(IndexError::Invalid("string too long".into()));
    }
    if !index.explained.iter().all(Explanation::is_valid) {
        return Err(IndexError::Invalid("bad explanation".into()));
    }
    Ok(index)
}

impl Index {
    pub fn shipped() -> Self {
        parse_index(SHIPPED.as_bytes()).unwrap_or_default()
    }

    /// What is known about these files of this program.
    pub fn known(&self, app: &AppKey, files: &[Rewrite]) -> Vec<Explanation> {
        let name = |path: &str| pattern(path.rsplit('\\').next().unwrap_or(path));
        let written: Vec<String> = files.iter().map(|f| name(&f.path)).collect();
        self.explained
            .iter()
            .filter(|e| app.publisher.as_ref() == Some(&e.publisher))
            .filter(|e| e.program.eq_ignore_ascii_case(&app.program))
            .filter(|e| e.files.iter().any(|f| written.contains(&name(f))))
            .cloned()
            .collect()
    }

    pub fn community(&self, app: &AppKey) -> Option<Community> {
        let publisher = app.publisher.as_ref()?;
        self.entries
            .iter()
            .filter(|e| &e.publisher == publisher && e.program.eq_ignore_ascii_case(&app.program))
            .map(|e| e.busy_day)
            .max()
            .map(|busy_day| Community { busy_day })
    }
}

/// Apps that never raise volume alerts. Unsigned programs can never be excluded.
#[derive(Debug, Default)]
pub struct Exclusions(pub Vec<AppKey>);

impl Exclusions {
    pub fn contains(&self, app: &AppKey) -> bool {
        app.publisher.is_some() && self.0.contains(app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(busy: u64) -> String {
        format!(
            r#"{{"program":"steam.exe","publisher":"Valve","version":"1","typical_day":1,
            "busy_day":{busy},"locations":[],"rewrite_ratio":1}}"#
        )
    }
    fn app(publisher: Option<&str>) -> AppKey {
        AppKey {
            publisher: publisher.map(Into::into),
            program: "steam.exe".into(),
        }
    }

    #[test]
    fn shipped_index_parses() {
        assert!(parse_index(include_bytes!("../../../index/index.json")).is_ok());
        assert!(parse_index(SHIPPED.as_bytes()).is_ok());
    }
    #[test]
    fn matches_publisher_and_program_taking_the_busiest_version() {
        let text = format!(r#"{{"entries":[{},{}]}}"#, entry(10), entry(30));
        let index = parse_index(text.as_bytes()).unwrap();
        assert_eq!(index.community(&app(Some("Valve"))).unwrap().busy_day, 30);
        assert!(index.community(&app(Some("Other"))).is_none());
    }
    #[test]
    fn rejects_oversize() {
        assert!(parse_index(&vec![b' '; 5_000_001]).is_err());
    }
    #[test]
    fn rejects_unknown_field() {
        assert!(parse_index(br#"{"entries":[],"run":"x"}"#).is_err());
    }
    #[test]
    fn rejects_truncated() {
        assert!(parse_index(br#"{"entries":["#).is_err());
    }
    #[test]
    fn rejects_long_strings() {
        let long = entry(1).replace("Valve", &"a".repeat(201));
        assert!(parse_index(format!(r#"{{"entries":[{long}]}}"#).as_bytes()).is_err());
    }
    fn explained(link: &str) -> String {
        format!(
            r#"{{"entries":[],"explained":[{{"publisher":"Valve","program":"steam.exe","files":["w-0.db"],
            "what":"Its log.","avoidable":true,"fix":"Turn it off.","cost":"No log.","link":"{link}"}}]}}"#
        )
    }
    fn rewrote(path: &str) -> Rewrite {
        Rewrite {
            path: path.into(),
            written: 1,
            size: 1,
            hours: 1,
        }
    }

    #[test]
    fn explains_only_the_files_it_knows_of_the_right_program() {
        let link = format!("{LINKS}docs/x.md");
        let index = parse_index(explained(&link).as_bytes()).unwrap();
        let valve = app(Some("Valve"));
        assert_eq!(index.known(&valve, &[rewrote(r"C:\a\W-000012.db")]).len(), 1);
        assert!(index.known(&valve, &[rewrote(r"C:\a\other.db")]).is_empty());
        assert!(index
            .known(&app(None), &[rewrote(r"C:\a\w-000012.db")])
            .is_empty());
    }
    #[test]
    fn an_explanation_can_only_link_to_this_project() {
        for link in [
            "https://example.com/",
            "file:///c:/x.exe",
            &format!("{LINKS}../../../evil"),
        ] {
            assert!(parse_index(explained(link).as_bytes()).is_err(), "{link}");
        }
        let long = explained(&format!("{LINKS}docs/x.md")).replace("Its log.", &"a".repeat(401));
        assert!(parse_index(long.as_bytes()).is_err());
        let lines = explained(&format!("{LINKS}docs/x.md")).replace("Its log.", r"a\nb");
        assert!(parse_index(lines.as_bytes()).is_err());
        let names = explained(&format!("{LINKS}docs/x.md")).replace("w-0.db", r"w-0.db\nAdvice");
        assert!(parse_index(names.as_bytes()).is_err());
    }
    #[test]
    fn the_list_shipped_with_the_app_knows_what_was_measured() {
        let index = Index::shipped();
        let of = |publisher: &str, program: &str, path: &str| {
            let app = AppKey {
                publisher: Some(publisher.into()),
                program: program.into(),
            };
            index.known(&app, &[rewrote(path)]).len()
        };
        assert_eq!(of("Intel Corporation", "esrv_svc.exe", r"C:\i\w-000011.db"), 1);
        assert_eq!(
            of("Mozilla Corporation", "firefox.exe", r"C:\p\recovery.jsonlz4"),
            1
        );
        assert_eq!(
            of("Mozilla Corporation", "firefox.exe", r"C:\p\places.sqlite-wal"),
            1
        );
    }
    #[test]
    fn a_list_from_before_explanations_does_not_remove_the_shipped_ones() {
        let old = parse_index(br#"{"entries":[]}"#).unwrap();
        assert_eq!(old.explained, Index::shipped().explained);
        assert!(!old.explained.is_empty());
        // One that says there are none takes them back.
        let none = parse_index(br#"{"entries":[],"explained":[]}"#).unwrap();
        assert!(none.explained.is_empty());
    }
    #[test]
    fn name_alone_is_not_excluded() {
        let ex = Exclusions(vec![app(Some("Valve"))]);
        assert!(ex.contains(&app(Some("Valve"))));
        assert!(!ex.contains(&app(None)));
        assert!(!ex.contains(&app(Some("Other"))));
        assert!(!Exclusions(vec![app(None)]).contains(&app(None)));
    }
}
