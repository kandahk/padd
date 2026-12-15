//! API keys live in the OS keychain (macOS Keychain, Linux Secret Service).
//! If no keychain is available (for example a headless Linux box), we fall
//! back to a credentials file readable only by the current user.

use crate::config;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;

const SERVICE: &str = "padd";

fn fallback_path() -> Result<PathBuf> {
    Ok(config::dir()?.join("credentials.toml"))
}

fn read_fallback() -> Result<BTreeMap<String, String>> {
    let p = fallback_path()?;
    if !p.exists() {
        return Ok(BTreeMap::new());
    }
    Ok(toml::from_str(&std::fs::read_to_string(&p)?)?)
}

fn write_fallback(map: &BTreeMap<String, String>) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(config::dir()?)?;
    let p = fallback_path()?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&p)
        .with_context(|| format!("writing {}", p.display()))?;
    f.write_all(toml::to_string(map)?.as_bytes())?;
    Ok(())
}

pub enum Stored {
    Keychain,
    File(PathBuf),
}

pub fn set(account: &str, secret: &str) -> Result<Stored> {
    let keychain = keyring::Entry::new(SERVICE, account).and_then(|e| e.set_password(secret));
    match keychain {
        Ok(()) => {
            // Make sure an old plain-file copy doesn't linger.
            let mut map = read_fallback().unwrap_or_default();
            if map.remove(account).is_some() {
                write_fallback(&map)?;
            }
            Ok(Stored::Keychain)
        }
        Err(_) => {
            let mut map = read_fallback()?;
            map.insert(account.to_string(), secret.to_string());
            write_fallback(&map)?;
            Ok(Stored::File(fallback_path()?))
        }
    }
}

pub fn get(account: &str) -> Result<Option<String>> {
    if let Ok(p) = keyring::Entry::new(SERVICE, account).and_then(|e| e.get_password()) {
        return Ok(Some(p));
    }
    Ok(read_fallback()?.remove(account))
}

pub fn delete(account: &str) -> Result<()> {
    if let Ok(entry) = keyring::Entry::new(SERVICE, account) {
        let _ = entry.delete_credential();
    }
    let mut map = read_fallback()?;
    if map.remove(account).is_some() {
        write_fallback(&map)?;
    }
    Ok(())
}
