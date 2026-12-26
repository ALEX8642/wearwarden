use crate::{rules::Community, sample::AppKey, scrub::Signature};
use serde::Deserialize;

const MAX_BYTES: usize = 5_000_000;
const MAX_STRING: usize = 200;

/// Community signatures. Plain data: it is only ever compared against.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub entries: Vec<Signature>,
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
    Ok(index)
}

impl Index {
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
    #[test]
    fn name_alone_is_not_excluded() {
        let ex = Exclusions(vec![app(Some("Valve"))]);
        assert!(ex.contains(&app(Some("Valve"))));
        assert!(!ex.contains(&app(None)));
        assert!(!ex.contains(&app(Some("Other"))));
        assert!(!Exclusions(vec![app(None)]).contains(&app(None)));
    }
}
