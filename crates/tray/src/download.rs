//! All of WearWarden's networking: the community list and update checks, as a normal user.
use crate::{client, send, settings};
use std::{
    io::Read,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use wearwarden_core::{diag::Code, present::should_fetch, protocol::Request, recorder};

const INDEX: &str = "https://raw.githubusercontent.com/ALEX8642/wearwarden/main/index/index.json";
const LATEST: &str = "https://api.github.com/repos/ALEX8642/wearwarden/releases/latest";
const LARGEST: u64 = 5_000_000;
const LARGEST_PACKAGE: u64 = 100_000_000;
const LONGEST: Duration = Duration::from_secs(900);

fn get_bytes(url: &str, largest: u64) -> Option<Vec<u8>> {
    // Without a limit, a connection lost to sleep or a network change would hang this thread.
    let request = ureq::get(url)
        .config()
        .timeout_global(Some(LONGEST))
        .build()
        .header("User-Agent", "wearwarden");
    let response = match request.call() {
        Ok(response) => response,
        // Nothing published yet is not a failure.
        Err(ureq::Error::StatusCode(404)) => return None,
        Err(e) => {
            let status = match e {
                ureq::Error::StatusCode(code) => Some(code.into()),
                _ => None,
            };
            recorder::fault(Code::Download, status);
            return None;
        }
    };
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(largest + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= largest).then_some(bytes)
}

fn get(url: &str) -> Option<String> {
    String::from_utf8(get_bytes(url, LARGEST)?).ok()
}

struct Release {
    version: String,
    setup: Option<String>,
    signature: Option<String>,
}

fn newer_release() -> Option<Release> {
    let release: serde_json::Value = serde_json::from_str(&get(LATEST)?).ok()?;
    let version = release
        .get("tag_name")?
        .as_str()?
        .trim_start_matches('v')
        .to_string();
    let parse = |v: &str| -> Option<Vec<u32>> { v.split('.').map(|n| n.parse().ok()).collect() };
    let asset = |suffix: &str| {
        release.get("assets")?.as_array()?.iter().find_map(|a| {
            let url = a.get("browser_download_url")?.as_str()?;
            url.ends_with(suffix).then(|| url.to_string())
        })
    };
    (parse(&version)? > parse(env!("CARGO_PKG_VERSION"))?).then(|| Release {
        setup: asset("setup.exe"),
        signature: asset("setup.exe.sig"),
        version,
    })
}

/// Hand the package to the service, which installs it only if the admin chose silent updates and
/// the signature holds.
fn try_install(release: &Release) -> Option<()> {
    // Ask first: there is no point writing 100 MB the service would refuse.
    if !matches!(
        client::ask(&Request::SilentUpdates),
        Ok(wearwarden_core::protocol::Response::Flag(true))
    ) {
        return None;
    }
    let package = std::env::temp_dir().join("wearwarden-setup.exe");
    let signature = get_bytes(release.signature.as_ref()?, 64)?;
    std::fs::write(&package, get_bytes(release.setup.as_ref()?, LARGEST_PACKAGE)?).ok()?;
    let request = Request::Update {
        package: package.to_string_lossy().into_owned(),
        signature,
        version: release.version.clone(),
    };
    matches!(client::ask(&request), Ok(wearwarden_core::protocol::Response::Ok)).then_some(())
}

/// Runs for the life of the tray app.
pub fn run(shared: Arc<Mutex<settings::Settings>>, notify: impl Fn(&str)) {
    let cache = settings::folder().join("index.json");
    let (mut fetched, mut checked) = (None, None);
    loop {
        let choices = shared.lock().map(|s| s.clone()).unwrap_or_default();
        // First, so that nothing on the network can hold them up. The service keeps these, but
        // may have missed a change while it was down.
        if let Ok(text) = std::fs::read_to_string(&cache) {
            let _ = client::ask(&Request::SetIndex(text));
        }
        let _ = client::ask(&Request::SetSensitivity(choices.sensitivity));
        let _ = client::ask(&choices.exclusions());
        let today = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| (d.as_secs() / 86_400) as u32);
        if should_fetch(choices.download_list, fetched, today) {
            if let Some(text) = get(INDEX) {
                fetched = Some(today);
                // Keep the last good list; rewrite it only if it changed.
                let accepted = matches!(
                    client::ask(&Request::SetIndex(text.clone())),
                    Ok(wearwarden_core::protocol::Response::Ok)
                );
                if accepted && std::fs::read_to_string(&cache).ok().as_deref() != Some(&text) {
                    let saved = std::fs::create_dir_all(settings::folder())
                        .and_then(|()| std::fs::write(&cache, &text));
                    if let Err(e) = saved {
                        recorder::fault(Code::Settings, e.raw_os_error());
                    }
                }
            }
        }
        if should_fetch(choices.check_updates, checked, today) {
            checked = Some(today);
            if let Some(release) = newer_release() {
                let version = &release.version;
                match try_install(&release) {
                    Some(()) => notify(&format!("WearWarden is updating to {version}.")),
                    None => notify(&format!("WearWarden {version} is available.")),
                }
            }
        }
        if choices.auto_reports == Some(true) {
            send::queue_automatic();
        }
        send::flush();
        recorder::flush_due();
        std::thread::sleep(Duration::from_secs(600));
    }
}
