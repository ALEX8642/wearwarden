//! Run by the owner, never by CI.
//!   cargo run --example release_sign -- keygen <private-key-file>
//!   cargo run --example release_sign -- sign <private-key-file> <version> <setup.exe>
use ed25519_dalek::{Signer, SigningKey};
use std::{env, error::Error, fs, io::Write};
use wearwarden_core::update::signed_message;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["keygen", file] => {
            let mut secret = [0u8; 32];
            getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(file)?.write_all(&secret)?;
            println!(
                "build releases with WEARWARDEN_UPDATE_KEY={}",
                hex(SigningKey::from_bytes(&secret).verifying_key().as_bytes())
            );
        }
        ["sign", file, version, package] => {
            let secret: [u8; 32] = fs::read(file)?.try_into().map_err(|_| "not a key file")?;
            let signature =
                SigningKey::from_bytes(&secret).sign(&signed_message(version, &fs::read(package)?));
            fs::write(format!("{package}.sig"), signature.to_bytes())?;
            println!("wrote {package}.sig");
        }
        _ => return Err("usage: keygen <file> | sign <file> <version> <setup.exe>".into()),
    }
    Ok(())
}
