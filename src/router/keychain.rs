//! The router password in the system keychain.

use keyring::{Entry, Error};

const SERVICE: &str = "longwire";

pub fn load(account: &str) -> Option<String> {
    Entry::new(SERVICE, account).ok()?.get_password().ok()
}

pub fn save(account: &str, password: &str) -> Result<(), String> {
    Entry::new(SERVICE, account)
        .and_then(|entry| entry.set_password(password))
        .map_err(|e| format!("The system keychain did not save it: {e}."))
}

pub fn delete(account: &str) -> Result<(), String> {
    match Entry::new(SERVICE, account).and_then(|entry| entry.delete_credential()) {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("The system keychain did not remove it: {e}.")),
    }
}
