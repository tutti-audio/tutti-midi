//! The settings of admission: how a Host decides whether an Invitation becomes a Session, and what
//! a Client gives to be admitted.

use std::fmt;
use std::time::Duration;
use tutti_network_midi::authentication::{Admission, Credentials, Username};
use tutti_ump::unicode::BoundedTextError;

use super::Builder;
use crate::Error;

/// `text` as the [`Username`] of `setting`, or an [`Error::InvalidInput`] that names the setting
/// and keeps the text type's error as its source.
pub(super) fn username(setting: &'static str, text: &str) -> Result<Username, Error> {
    text.parse()
        .map_err(|source: BoundedTextError| Error::refused(setting, source.to_string(), source))
}

/// How a Host decides whether an Invitation becomes a Session, as the strings the application gave.
/// A shared secret or a password. Its `Debug` does not print it, so neither does a
/// [`Builder`]'s.
pub(super) struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

#[derive(Debug)]
pub(super) enum Admit {
    Invitation,
    All,
    SharedSecret(Secret),
    Users(Vec<(String, Secret)>),
}

impl Builder {
    /// Sets the shared secret the Client uses to answer the Host's authentication challenge: the
    /// Host sends a random one-time value (a CryptoNonce) and the Client answers with a digest of it
    /// and the secret (M2-124 sections 6.7 to 6.9). Only [`connect`](Self::connect) uses it; a
    /// Host ignores it.
    ///
    /// It can be combined with [`user`](Self::user): the Client then answers whichever challenge
    /// the Host sends. By default the Client has no secret and cannot answer a challenge.
    #[must_use]
    pub fn secret(mut self, secret: &str) -> Self {
        self.secret = Some(secret.into());
        self
    }

    /// Sets the username and password a Client answers a user authentication challenge with
    /// (M2-124 section 6.10). Only [`connect`](Self::connect) uses it; a Host ignores it.
    ///
    /// A username that is empty, contains a NUL or a leading Byte Order Mark, or is longer than 988
    /// bytes is refused where the link is made. By default the Client has no user.
    #[must_use]
    pub fn user(mut self, username: &str, password: &str) -> Self {
        self.user = Some((username.to_owned(), password.into()));
        self
    }

    /// Makes a Host admit every Client that invites it, with no authentication and no answer from
    /// the application. Only [`host`](Self::host) uses it; a Client ignores it.
    ///
    /// [`admit_all`](Self::admit_all), [`shared_secret`](Self::shared_secret) and
    /// [`users`](Self::users) each replace the others: the last one called wins. When none is
    /// called, every Invitation is reported as an
    /// [`Event::Invitation`](tutti_network_midi::Event::Invitation) that the application answers
    /// with [`accept`](crate::NetworkLink::accept) or [`reject`](crate::NetworkLink::reject), so no Client is
    /// admitted by default. M2-124 section 6.4 leaves the decision to the Host.
    #[must_use]
    pub fn admit_all(mut self) -> Self {
        self.admit = Admit::All;
        self
    }

    /// Makes a Host admit the Clients that answer an authentication challenge with `secret`
    /// (M2-124 sections 6.7 to 6.9). Only [`host`](Self::host) uses it; a Client ignores it.
    ///
    /// The last of [`admit_all`](Self::admit_all), this and [`users`](Self::users) wins.
    #[must_use]
    pub fn shared_secret(mut self, secret: &str) -> Self {
        self.admit = Admit::SharedSecret(secret.into());
        self
    }

    /// Makes a Host admit the Clients that answer a user authentication challenge, one answered
    /// with a username and password, with one of these `(username, password)` pairs (M2-124
    /// section 6.10). Only [`host`](Self::host) uses
    /// it; a Client ignores it.
    ///
    /// A username that is empty, contains a NUL or a leading Byte Order Mark, or is longer than 988
    /// bytes is refused where the link is made. The last of [`admit_all`](Self::admit_all),
    /// [`shared_secret`](Self::shared_secret) and this wins.
    #[must_use]
    pub fn users<'a>(mut self, users: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        self.admit = Admit::Users(
            users
                .into_iter()
                .map(|(username, password)| (username.to_owned(), password.into()))
                .collect(),
        );
        self
    }

    /// Sets the most Clients that can have a Session with a Host at once. M2-124 chapter 8 lets a
    /// Host limit its Sessions and has it answer an Invitation past the limit with a Bye whose
    /// reason is 0x40, "Invitation Failed: too many opened sessions". Only [`host`](Self::host)
    /// uses it.
    ///
    /// The default is 16: M2-124 does not specify a value.
    #[must_use]
    pub fn max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions;
        self
    }

    /// Sets how many failed answers to a challenge a Host takes from a Client before it refuses
    /// the Invitation (M2-124 section 6.7). Only [`host`](Self::host) uses it. Zero is refused
    /// where the link is made.
    ///
    /// The default is 5: M2-124 does not specify a value.
    #[must_use]
    pub fn max_auth_failures(mut self, failures: u8) -> Self {
        self.max_auth_failures = failures;
        self
    }

    /// Sets how long a Host delays its answer to a Client's first failed answer to a challenge;
    /// each later failure doubles it (M2-124 section 6.7). Only [`host`](Self::host) uses it.
    ///
    /// The default is 100 ms, the setting M2-124 section 6.7 suggests.
    ///
    /// Must be between 1 ms and 1 h.
    #[must_use]
    pub fn auth_failure_delay(mut self, delay: Duration) -> Self {
        self.auth_failure_delay = delay;
        self
    }

    /// The Client's secrets, the username checked.
    pub(super) fn credentials(&self) -> Result<Credentials, Error> {
        let mut credentials = Credentials::default();
        if let Some(secret) = &self.secret {
            credentials = credentials.secret(secret.0.as_str());
        }
        if let Some((name, password)) = &self.user {
            credentials = credentials.user(username("user", name)?, password.0.as_str());
        }
        Ok(credentials)
    }

    /// The Host's admission, each username checked.
    pub(super) fn admission(&self) -> Result<Admission, Error> {
        Ok(match &self.admit {
            Admit::Invitation => Admission::Invitation,
            Admit::All => Admission::Open,
            Admit::SharedSecret(secret) => Admission::SharedSecret(secret.0.as_str().into()),
            Admit::Users(users) => Admission::Users(
                users
                    .iter()
                    .map(|(name, password)| Ok((username("users", name)?, password.0.clone())))
                    .collect::<Result<Vec<_>, Error>>()?
                    .into(),
            ),
        })
    }
}
