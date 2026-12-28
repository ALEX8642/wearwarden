/// One program, identified without its install folder so updates keep their history.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct AppKey {
    pub publisher: Option<String>,
    /// Lowercase executable file name.
    pub program: String,
}
