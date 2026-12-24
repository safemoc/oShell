pub(crate) mod identity;
use std::fmt;
use std::sync::{Mutex, OnceLock};

use zeroize::Zeroizing;

const SERVICE: &str = super::PROFILE.ssh_service;
const SYNC_SERVICE: &str = super::PROFILE.sync_service;
const SYNC_PHRASE_ID: &str = "auto-sync-phrase";

static SYNC_PHRASE_CACHE: OnceLock<Mutex<Option<Secret>>> = OnceLock::new();

fn sync_phrase_cache() -> &'static Mutex<Option<Secret>> {
    SYNC_PHRASE_CACHE.get_or_init(|| Mutex::new(None))
}

#[derive(Clone, Default)]
pub(crate) struct Secret(Zeroizing<String>);

impl Secret {
    pub(crate) fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    pub(crate) fn valid(&self) -> bool {
        self.0.len() <= 1022 && !self.0.contains(['\0', '\n', '\r'])
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Default)]
pub(crate) enum Source {
    #[default]
    Prompt,
    Saved(String),
    Supplied(Secret),
}

impl Source {
    pub(crate) fn resolve(self) -> keyring::Result<Option<Secret>> {
        match self {
            Self::Prompt => Ok(None),
            Self::Saved(id) => keyring::Entry::new(SERVICE, &id)?
                .get_password()
                .map(|password| Some(Secret::new(password))),
            Self::Supplied(password) => Ok(Some(password)),
        }
    }
}

pub(crate) fn save(id: &str, password: &Secret) -> keyring::Result<()> {
    keyring::Entry::new(SERVICE, id)?.set_password(password.expose())
}

pub(crate) fn saved(id: &str) -> keyring::Result<Option<Secret>> {
    match keyring::Entry::new(SERVICE, id)?.get_password() {
        Ok(password) => Ok(Some(Secret::new(password))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn remove(id: &str) -> keyring::Result<()> {
    match keyring::Entry::new(SERVICE, id)?.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()),
        result => result,
    }
}

pub(crate) fn save_sync_phrase(phrase: &Secret) -> keyring::Result<()> {
    keyring::Entry::new(SYNC_SERVICE, SYNC_PHRASE_ID)?.set_password(phrase.expose())?;
    if let Ok(mut cache) = sync_phrase_cache().lock() {
        *cache = Some(phrase.clone());
    }
    Ok(())
}

pub(crate) fn sync_phrase() -> keyring::Result<Option<Secret>> {
    match keyring::Entry::new(SYNC_SERVICE, SYNC_PHRASE_ID)?.get_password() {
        Ok(password) => Ok(Some(Secret::new(password))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Loads the auto-sync phrase once and keeps it for the process lifetime so a
/// five-minute sync interval does not repeatedly unlock the system keyring.
/// Changes made through `save_sync_phrase`/`remove_sync_phrase` update it.
pub(crate) fn cached_sync_phrase() -> keyring::Result<Option<Secret>> {
    if let Ok(cache) = sync_phrase_cache().lock() {
        if let Some(phrase) = cache.as_ref() {
            return Ok(Some(phrase.clone()));
        }
    }
    let phrase = sync_phrase()?;
    if let (Some(phrase), Ok(mut cache)) = (phrase.as_ref(), sync_phrase_cache().lock()) {
        *cache = Some(phrase.clone());
    }
    Ok(phrase)
}

pub(crate) fn remove_sync_phrase() -> keyring::Result<()> {
    let result = match keyring::Entry::new(SYNC_SERVICE, SYNC_PHRASE_ID)?.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()),
        result => result,
    };
    if let Ok(mut cache) = sync_phrase_cache().lock() {
        *cache = None;
    }
    result
}
