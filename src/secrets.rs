//! API keys live in the OS keychain (macOS Keychain, Linux Secret Service).
//! If no keychain is available (for example a headless Linux box), we fall
//! back to a credentials file readable only by the current user. Users can
//! also choose that file on purpose, to avoid keychain prompts.
//!
//! Keys are read once per run and kept in memory, so a padd session asks the
//! keychain at most once, not on every request.

use crate::config;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;

const SERVICE: &str = "padd";

/// Keys already read in this run (None: known to be missing).
static CACHE: std::sync::Mutex<BTreeMap<String, Option<String>>> =
    std::sync::Mutex::new(BTreeMap::new());

fn remember(account: &str, value: Option<String>) {
    if let Ok(mut c) = CACHE.lock() {
        c.insert(account.to_string(), value);
    }
}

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

/// What this OS calls its key store, for messages to the user.
pub fn keychain_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS Keychain"
    } else {
        "system keyring (Secret Service)"
    }
}

/// The key-store choice shown in `/provider`, with what to expect on this OS.
pub fn keychain_choice() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS Keychain (safest; may ask for your password after each padd upgrade)"
    } else {
        "System keyring, such as GNOME Keyring or KWallet (safest; needs a desktop session)"
    }
}

pub enum Stored {
    Keychain,
    File(PathBuf),
}

/// Where to keep a key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Store {
    Keychain,
    File,
}

pub fn set(account: &str, secret: &str, store: Store) -> Result<Stored> {
    let keychain = match store {
        Store::Keychain => {
            keyring::Entry::new(SERVICE, account).and_then(|e| e.set_password(secret))
        }
        Store::File => Err(keyring::Error::NoEntry),
    };
    let stored = match keychain {
        Ok(()) => {
            // Make sure an old plain-file copy doesn't linger.
            let mut map = read_fallback().unwrap_or_default();
            if map.remove(account).is_some() {
                write_fallback(&map)?;
            }
            Stored::Keychain
        }
        Err(_) => {
            let mut map = read_fallback()?;
            map.insert(account.to_string(), secret.to_string());
            write_fallback(&map)?;
            if store == Store::File {
                // Don't leave a second copy in the keychain.
                if let Ok(entry) = keyring::Entry::new(SERVICE, account) {
                    let _ = entry.delete_credential();
                }
            }
            Stored::File(fallback_path()?)
        }
    };
    remember(account, Some(secret.to_string()));
    Ok(stored)
}

/// Where the key for `account` is kept now, if anywhere, without touching
/// the keychain when the file has it.
pub fn stored_in_file(account: &str) -> bool {
    read_fallback().is_ok_and(|m| m.contains_key(account))
}

pub fn get(account: &str) -> Result<Option<String>> {
    if let Some(v) = CACHE.lock().ok().and_then(|c| c.get(account).cloned()) {
        return Ok(v);
    }
    // The file first: reading it never prompts.
    let value = match read_fallback()?.remove(account) {
        Some(k) => Some(k),
        None => keyring::Entry::new(SERVICE, account)
            .and_then(|e| e.get_password())
            .ok(),
    };
    remember(account, value.clone());
    Ok(value)
}

pub fn delete(account: &str) -> Result<()> {
    remember(account, None);
    if let Ok(entry) = keyring::Entry::new(SERVICE, account) {
        let _ = entry.delete_credential();
    }
    let mut map = read_fallback()?;
    if map.remove(account).is_some() {
        write_fallback(&map)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn file_store_is_private_and_read_once() {
        let dir = std::env::temp_dir().join(format!("padd-secrets-{}", std::process::id()));
        // SAFETY: no other test reads XDG_CONFIG_HOME.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
        let acct = "test-provider";

        let stored = set(acct, "sk-test", Store::File).unwrap();
        assert!(matches!(stored, Stored::File(_)));
        assert!(stored_in_file(acct));
        let path = fallback_path().unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        // Later reads come from memory, even if the file goes away.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(get(acct).unwrap().as_deref(), Some("sk-test"));

        delete(acct).unwrap();
        assert_eq!(get(acct).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
