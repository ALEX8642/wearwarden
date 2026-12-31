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
const SHIPPED: &str = include_str!("../../../index/v3.json");

/// Why a known program writes these files, and what can be done. Only words: an alert still appears,
/// and nothing here changes a program's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
        let names = [&self.publisher, &self.program].into_iter().chain(&self.files);
        let texts = [Some(&self.what), self.fix.as_ref(), self.cost.as_ref()];
        names.into_iter().all(|s| plain(s, MAX_STRING))
            && texts.into_iter().flatten().all(|s| plain(s, MAX_TEXT))
            && is_ours(&self.link)
    }
}

fn plain(s: &str, most: usize) -> bool {
    s.len() <= most && !s.chars().any(char::is_control)
}

fn is_ours(link: &str) -> bool {
    plain(link, MAX_STRING) && link.starts_with(LINKS) && !link.contains("..")
}

/// A program measured writing far more than it needs to, and the version that solved it, if one did.
/// Like an explanation, only words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// What people know the program as.
    pub name: String,
    pub publisher: String,
    pub program: String,
    /// The version it was measured in, as the program calls it.
    pub measured: String,
    /// The first version of the file `program` that has the problem, if earlier ones do not.
    #[serde(default)]
    pub since: Option<String>,
    /// The first version of the file `program` that no longer has it.
    #[serde(default)]
    pub fixed_in: Option<String>,
    pub what: String,
    #[serde(default)]
    pub fix: Option<String>,
    pub link: String,
}

impl Problem {
    fn is_valid(&self) -> bool {
        let names = [&self.name, &self.publisher, &self.program, &self.measured];
        let versions = [&self.since, &self.fixed_in];
        names.into_iter().all(|s| plain(s, MAX_STRING))
            && [Some(&self.what), self.fix.as_ref()]
                .into_iter()
                .flatten()
                .all(|s| plain(s, MAX_TEXT))
            && versions.into_iter().flatten().all(|v| numbers(v).is_some())
            && is_ours(&self.link)
    }

    fn is_of(&self, app: &AppKey) -> bool {
        app.publisher.as_ref() == Some(&self.publisher) && self.program.eq_ignore_ascii_case(&app.program)
    }

    /// Whether this version of the file has the problem. One that cannot be read is not accused of
    /// anything that depends on it.
    fn affects(&self, version: Option<&str>) -> bool {
        let installed = version.and_then(numbers);
        let compare = |with: &Option<String>, affected: fn(&[u32; 4], &[u32; 4]) -> bool| match with {
            None => true,
            Some(with) => numbers(with)
                .zip(installed)
                .is_some_and(|(with, installed)| affected(&installed, &with)),
        };
        compare(&self.since, |installed, since| installed >= since)
            && compare(&self.fixed_in, |installed, fixed| installed < fixed)
    }

    /// The same problem is news again once there is a version that solves it.
    pub fn id(&self) -> String {
        let fixed = self.fixed_in.as_deref().unwrap_or("");
        format!("{}/{}/{fixed}", self.publisher, self.program)
    }
}

/// A version as Windows keeps it, such as 1.2.3.4. Missing parts are 0.
fn numbers(version: &str) -> Option<[u32; 4]> {
    let mut numbers = [0; 4];
    for (at, part) in version.split('.').enumerate() {
        *numbers.get_mut(at)? = part.parse().ok()?;
    }
    Some(numbers)
}

/// Community signatures. Plain data: it is only ever compared against. What later versions add to the
/// list is passed over, so that this one can go on using the rest.
#[derive(Debug, Default, Deserialize)]
pub struct Index {
    pub entries: Vec<Signature>,
    #[serde(default = "shipped_explanations")]
    pub explained: Vec<Explanation>,
    #[serde(default = "shipped_problems")]
    pub problems: Vec<Problem>,
}

/// For a list from before there were any, such as a tray of an earlier version sends.
fn shipped_explanations() -> Vec<Explanation> {
    Index::shipped().explained
}

fn shipped_problems() -> Vec<Problem> {
    Index::shipped().problems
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
    if !index.problems.iter().all(Problem::is_valid) {
        return Err(IndexError::Invalid("bad problem".into()));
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

    /// Whether anything about this program is listed as a problem, in any version.
    pub fn is_listed(&self, app: &AppKey) -> bool {
        self.problems.iter().any(|p| p.is_of(app))
    }

    /// The problem this version of the program is known to have.
    pub fn problem(&self, app: &AppKey, version: Option<&str>) -> Option<&Problem> {
        self.problems.iter().find(|p| p.is_of(app) && p.affects(version))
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
    fn what_a_later_version_adds_to_the_list_does_not_spoil_the_rest() {
        let text = format!(r#"{{"entries":[{}],"later":[{{"x":1}}]}}"#, entry(10));
        assert_eq!(parse_index(text.as_bytes()).unwrap().entries.len(), 1);
    }
    fn problem(more: &str) -> Index {
        let text = format!(
            r#"{{"entries":[],"problems":[{{"name":"Steam","publisher":"Valve","program":"steam.exe",
            "measured":"1",{more}"what":"Its log.","later":1,"link":"{LINKS}docs/x.md"}}]}}"#
        );
        parse_index(text.as_bytes()).unwrap()
    }

    #[test]
    fn without_a_fix_every_version_has_the_problem() {
        let index = problem("");
        let valve = app(Some("Valve"));
        assert!(index.is_listed(&valve));
        assert!(index.problem(&valve, Some("9.9")).is_some());
        assert!(index.problem(&valve, None).is_some());
        for other in [app(None), app(Some("Other"))] {
            assert!(!index.is_listed(&other) && index.problem(&other, Some("1")).is_none());
        }
    }
    #[test]
    fn only_versions_before_the_fix_have_the_problem() {
        let index = problem(r#""since":"1.2","fixed_in":"1.10.0.5","#);
        let has = |version| index.problem(&app(Some("Valve")), version).is_some();
        for version in ["1.2.0.0", "1.9.9.9", "1.10.0.4"] {
            assert!(has(Some(version)), "{version}");
        }
        for version in ["1.1.9.9", "1.10.0.5", "1.10.1", "2.0.0.0", "x", "1.2.3.4.5"] {
            assert!(!has(Some(version)), "{version}");
        }
        assert!(!has(None));
    }
    #[test]
    fn a_problem_has_to_be_plain_and_link_to_this_project() {
        let good = format!(
            r#"{{"entries":[],"problems":[{{"name":"n","publisher":"p","program":"a.exe","measured":"1",
            "fixed_in":"1.2","what":"w","link":"{LINKS}docs/x.md"}}]}}"#
        );
        assert!(parse_index(good.as_bytes()).is_ok());
        for (from, to) in [
            (LINKS, "https://example.com/"),
            (r#""1.2""#, r#""soon""#),
            (r#""w""#, r#""a\nb""#),
        ] {
            assert!(parse_index(good.replace(from, to).as_bytes()).is_err(), "{to}");
        }
    }
    #[test]
    fn both_lists_explain_the_same() {
        let earlier = parse_index(include_bytes!("../../../index/v2.json")).unwrap();
        assert_eq!(earlier.explained, Index::shipped().explained);
        // An earlier list says nothing about problems, so the shipped ones stay.
        assert_eq!(earlier.problems, Index::shipped().problems);
        assert!(!earlier.problems.is_empty());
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
