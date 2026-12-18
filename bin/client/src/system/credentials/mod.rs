pub(crate) mod identity;
use std::fmt;

use zeroize::Zeroizing;

const SERVICE: &str = super::PROFILE.ssh_service;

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

pub(crate) fn remove(id: &str) -> keyring::Result<()> {
    match keyring::Entry::new(SERVICE, id)?.delete_credential() {
        Err(keyring::Error::NoEntry) => Ok(()),
        result => result,
    }
}
