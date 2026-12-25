//! All of WearWarden's networking: the community list and update checks, as a normal user.
use crate::{client, settings};
use std::{
    io::Read,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use wearwarden_core::{present::should_fetch, protocol::Request};

const INDEX: &str = "https://raw.githubusercontent.com/ALEX8642/wearwarden/main/index/index.json";
const LATEST: &str = "https://api.github.com/repos/ALEX8642/wearwarden/releases/latest";
const LARGEST: u64 = 5_000_000;

fn get(url: &str) -> Option<String> {
    let response = ureq::get(url).header("User-Agent", "wearwarden").call().ok()?;
    let mut text = String::new();
    response.into_body().into_reader().take(LARGEST + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= LARGEST).then_some(text)
}

fn newer_release() -> Option<String> {
    let release: serde_json::Value = serde_json::from_str(&get(LATEST)?).ok()?;
    let tag = release.get("tag_name")?.as_str()?.trim_start_matches('v').to_string();
    let parse = |v: &str| -> Option<Vec<u32>> { v.split('.').map(|n| n.parse().ok()).collect() };
    (parse(&tag)? > parse(env!("CARGO_PKG_VERSION"))?).then_some(tag)
}

/// Runs for the life of the tray app.
pub fn run(shared: Arc<Mutex<settings::Settings>>, notify: impl Fn(&str)) {
    let cache = settings::folder().join("index.json");
    let (mut fetched, mut checked) = (None, None);
    loop {
        let choices = shared.lock().map(|s| s.clone()).unwrap_or_default();
        let today = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| (d.as_secs() / 86_400) as u32);
        if should_fetch(choices.download_list, fetched, today) {
            if let Some(text) = get(INDEX) {
                fetched = Some(today);
                // Keep the last good list; rewrite it only if it changed.
                let accepted = matches!(
                    client::ask(&Request::SetIndex(text.clone())),
                    Ok(wearwarden_core::protocol::Response::Ok)
                );
                if accepted && std::fs::read_to_string(&cache).ok().as_deref() != Some(&text) {
                    let _ = std::fs::create_dir_all(settings::folder());
                    let _ = std::fs::write(&cache, &text);
                }
            }
        }
        if should_fetch(choices.check_updates, checked, today) {
            checked = Some(today);
            if let Some(version) = newer_release() {
                notify(&format!("WearWarden {version} is available."));
            }
        }
        // The service forgets these when it restarts.
        if let Ok(text) = std::fs::read_to_string(&cache) {
            let _ = client::ask(&Request::SetIndex(text));
        }
        let _ = client::ask(&Request::SetSensitivity(choices.sensitivity));
        std::thread::sleep(Duration::from_secs(600));
    }
}
