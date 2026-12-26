use std::{path::Path, process::Command};

/// Which code this is: the commit, or WEARWARDEN_BUILD where there is no git to ask.
fn build() -> Option<String> {
    println!("cargo:rerun-if-env-changed=WEARWARDEN_BUILD");
    if let Ok(set) = std::env::var("WEARWARDEN_BUILD") {
        return Some(set);
    }
    // Changes with every commit and checkout. Naming a missing file would rebuild every time.
    let log = "../../.git/logs/HEAD";
    if Path::new(log).exists() {
        println!("cargo:rerun-if-changed={log}");
    }
    let git = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()?;
    let commit = String::from_utf8(git.stdout).ok()?.trim().to_string();
    (git.status.success() && !commit.is_empty()).then_some(commit)
}

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("WearWarden.Tray"))
            .expect("embed manifest");
        // The icon and version that Explorer and Task Manager show.
        #[cfg(windows)]
        winresource::WindowsResource::new()
            .set_icon("../../assets/icon.ico")
            .set("ProductName", "WearWarden")
            .set("FileDescription", "WearWarden")
            .compile()
            .expect("icon");
        println!("cargo:rerun-if-changed=../../assets/icon.ico");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!(
        "cargo:rustc-env=WEARWARDEN_BUILD={}",
        build().unwrap_or_else(|| "unknown".into())
    );
}
