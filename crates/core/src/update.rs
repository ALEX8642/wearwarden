//! Updates are installed only if signed with the project's key and newer than what is installed.
use ed25519_dalek::{Signature, VerifyingKey};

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
    let parse = |v: &str| -> Option<Vec<u32>> { v.split('.').map(|n| n.parse().ok()).collect() };
    match (parse(new), parse(installed)) {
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
    #[test]
    fn compares_versions_as_numbers() {
        assert_eq!(check(1, "0.10.0", b"package", "0.10.0", "0.9.0"), Ok(()));
    }
}
