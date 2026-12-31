//! What the tray and the service say to each other: a 4-byte length, then JSON.
use crate::{
    diag::Entry, engine::Alert, index::Problem, report::Working, rules::Sensitivity, sample::AppKey,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{self, Read, Write};

const MAX_MESSAGE: usize = 6_000_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    GetAlerts,
    Expected(u64),
    Snooze(u64),
    /// The user was told of a known problem, or has read about it.
    Told {
        id: String,
        read: bool,
    },
    /// Close an alert without silencing its program.
    Dismiss(u64),
    ShareText(u64),
    DeleteHistory,
    SetIndex(String),
    GetTop,
    GetExclusions,
    SetExclusions {
        add: Vec<AppKey>,
        remove: Vec<AppKey>,
    },
    SetSensitivity(Sensitivity),
    /// What is working, and what has failed.
    GetStatus,
    /// Detailed logging, which ends by itself after a day.
    SetDebug(bool),
    /// Whether the admin chose silent updates, asked before downloading anything.
    SilentUpdates,
    /// Install a downloaded package; the service verifies it first.
    Update {
        package: String,
        signature: Vec<u8>,
        version: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub parts: Vec<Working>,
    pub errors: Vec<Entry>,
    /// Only while debug logging is on.
    pub debug_log: Option<String>,
    /// The program closest to an alert about rewriting, if any is at least half way.
    #[serde(default)]
    pub nearest: Option<Nearest>,
    /// Known problems of programs that run here, until the user has read about them.
    #[serde(default)]
    pub notices: Vec<Notice>,
}

/// A program that runs here is listed as having a problem in the version it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub problem: Problem,
    /// The version of the file.
    pub version: Option<String>,
    /// The user has not been told yet.
    pub new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nearest {
    pub program: String,
    /// Bytes rewritten in the last 24 hours of use.
    pub rewritten: u64,
    /// How many of those hours had enough to count.
    pub hours: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Response {
    Alerts(Vec<Alert>),
    Text(Option<String>),
    Flag(bool),
    Apps(Vec<AppKey>),
    /// Who wrote the most, and over how many days that was.
    Top {
        apps: Vec<(AppKey, u64)>,
        days: u32,
    },
    Status(Status),
    Ok,
    Error(String),
}

pub fn write_message<T: Serialize>(to: &mut impl Write, message: &T) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    if body.len() > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "message too large"));
    }
    to.write_all(&(body.len() as u32).to_le_bytes())?;
    to.write_all(&body)?;
    to.flush()
}

pub fn read_message<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_survives_the_round_trip() {
        let mut wire = Vec::new();
        write_message(&mut wire, &Request::Snooze(3)).unwrap();
        assert_eq!(
            read_message::<Request>(&mut wire.as_slice()).unwrap(),
            Request::Snooze(3)
        );
    }
    #[test]
    fn an_oversize_length_is_refused_before_reading() {
        let wire = 7_000_000u32.to_le_bytes();
        assert!(read_message::<Request>(&mut wire.as_slice()).is_err());
    }
}
