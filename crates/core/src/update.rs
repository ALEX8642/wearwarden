//! Updates are installed only if signed with the project's key and newer than what is installed.
use ed25519_dalek::{Signature, VerifyingKey};

/// `1.2.3` as numbers. Anything else, such as `1.2.3-beta`, is not a version this can compare.
fn numbers(version: &str) -> Option<Vec<u32>> {
    let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let parts = version.split('.');
    parts.map(|n| n.parse().ok().filter(|_| digits(n))).collect()
}

/// A release on GitHub, and where its installer and that installer's signature are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub setup: Option<String>,
    pub signature: Option<String>,
}

/// The newest release in GitHub's list, if it is newer than what is installed. Pre-releases count:
/// so far there is nothing else.
pub fn newer_release(list: &str, installed: &str) -> Option<Release> {
    let list: Vec<serde_json::Value> = serde_json::from_str(list).ok()?;
    let version = |release: &serde_json::Value| {
        let tag = release.get("tag_name")?.as_str()?;
        numbers(tag.strip_prefix('v')?)
    };
    let published = list.iter().filter(|r| r["draft"] != true);
    let newest = published.max_by_key(|r| version(r))?;
    if version(newest)? <= numbers(installed)? {
        return None;
    }
    let asset = |suffix: &str| {
        let urls = newest.get("assets")?.as_array()?.iter();
        urls.filter_map(|a| a.get("browser_download_url")?.as_str())
            .find(|url| url.ends_with(suffix))
            .map(str::to_string)
    };
    Some(Release {
        version: newest["tag_name"].as_str()?.trim_start_matches('v').to_string(),
        setup: asset("setup.exe"),
        signature: asset("setup.exe.sig"),
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum UpdateError {
    BadSignature,
    NotNewer,
    BadVersion,
}

/// What the release key signs: the version and the package together.
pub fn signed_message(version: &str, package: &[u8]) -> Vec<u8> {
    [b"wearwarden-update\0", version.as_bytes(), b"\0", package].concat()
}

pub fn verify_update(
    package: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
    new: &str,
    installed: &str,
) -> Result<(), UpdateError> {
    let key = VerifyingKey::from_bytes(public_key).map_err(|_| UpdateError::BadSignature)?;
    let signature = Signature::from_slice(signature).map_err(|_| UpdateError::BadSignature)?;
    key.verify_strict(&signed_message(new, package), &signature)
        .map_err(|_| UpdateError::BadSignature)?;
    match (numbers(new), numbers(installed)) {
        (Some(new), Some(installed)) if new > installed => Ok(()),
        (Some(_), Some(_)) => Err(UpdateError::NotNewer),
        _ => Err(UpdateError::BadVersion),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }
    fn check(
        sign_with: u8,
        signed: &str,
        package: &[u8],
        claimed: &str,
        installed: &str,
    ) -> Result<(), UpdateError> {
        let signature = key(sign_with)
            .sign(&signed_message(signed, b"package"))
            .to_bytes();
        verify_update(
            package,
            &signature,
            key(1).verifying_key().as_bytes(),
            claimed,
            installed,
        )
    }

    #[test]
    fn a_newer_signed_package_is_accepted() {
        assert_eq!(check(1, "0.2.0", b"package", "0.2.0", "0.1.0"), Ok(()));
    }
    #[test]
    fn rejects_wrong_key() {
        assert_eq!(
            check(2, "0.2.0", b"package", "0.2.0", "0.1.0"),
            Err(UpdateError::BadSignature)
        );
    }
    #[test]
    fn rejects_tampered_package() {
        assert_eq!(
            check(1, "0.2.0", b"packagf", "0.2.0", "0.1.0"),
            Err(UpdateError::BadSignature)
        );
    }
    #[test]
    fn rejects_downgrade_and_same_version() {
        assert_eq!(
            check(1, "0.1.0", b"package", "0.1.0", "0.2.0"),
            Err(UpdateError::NotNewer)
        );
        assert_eq!(
            check(1, "0.1.0", b"package", "0.1.0", "0.1.0"),
            Err(UpdateError::NotNewer)
        );
    }
    #[test]
    fn rejects_relabelled_version() {
        assert_eq!(
            check(1, "0.1.0", b"package", "9.0.0", "0.2.0"),
            Err(UpdateError::BadSignature)
        );
    }
    fn found(tags: &[&str], installed: &str) -> Option<String> {
        let list: Vec<_> = tags
            .iter()
            .map(|t| serde_json::json!({"tag_name": t, "draft": false, "prerelease": true, "assets": []}))
            .collect();
        newer_release(&serde_json::to_string(&list).unwrap(), installed).map(|r| r.version)
    }
    #[test]
    fn finds_the_newest_release_whatever_the_order() {
        let tags = ["v0.3.0", "v0.10.0", "v0.4.0", "v0.1.0-alpha.4", "nightly"];
        assert_eq!(found(&tags, "0.3.0").as_deref(), Some("0.10.0"));
        assert_eq!(found(&tags, "0.10.0"), None);
        assert_eq!(found(&tags, "0.11.0"), None);
        assert_eq!(found(&["v0.4.0-beta", "v0.+5.0", "0.6.0"], "0.3.0"), None);
        assert_eq!(found(&[], "0.3.0"), None);
        assert_eq!(newer_release("{\"message\":\"rate limited\"}", "0.3.0"), None);
    }
    #[test]
    fn a_draft_is_not_out_yet_and_the_installer_and_signature_are_told_apart() {
        let list = r#"[{"tag_name":"v0.5.0","draft":true},{"tag_name":"v0.4.0","assets":[
            {"browser_download_url":"https://x/w-0.4.0-setup.exe.sig"},
            {"browser_download_url":"https://x/w-0.4.0-setup.exe"}]}]"#;
        let release = newer_release(list, "0.3.0").unwrap();
        assert_eq!(release.version, "0.4.0");
        assert_eq!(release.setup.as_deref(), Some("https://x/w-0.4.0-setup.exe"));
        assert_eq!(
            release.signature.as_deref(),
            Some("https://x/w-0.4.0-setup.exe.sig")
        );
    }
    #[test]
    fn compares_versions_as_numbers() {
        assert_eq!(check(1, "0.10.0", b"package", "0.10.0", "0.9.0"), Ok(()));
    }
}
