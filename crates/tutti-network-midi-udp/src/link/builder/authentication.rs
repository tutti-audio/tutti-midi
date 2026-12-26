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
    /// Sets the password a Client proves it knows when the Host asks.
    ///
    /// The Host sends a random one-time value (a CryptoNonce), and the Client answers with a digest
    /// of it and the secret (M2-124 sections 6.7 to 6.9). A Host ignores this setting.
    ///
    /// It can be combined with [`user`](Self::user): the Client answers whichever the Host asks. By
    /// default the Client has no secret and cannot answer. See the
    /// [type's example](Self#examples).
    #[must_use]
    pub fn secret(mut self, secret: &str) -> Self {
        self.secret = Some(secret.into());
        self
    }

    /// Sets the username and password a Client answers with when the Host asks for a user.
    ///
    /// This is M2-124 section 6.10. A Host ignores this setting. A username that is empty, contains
    /// a NUL or a leading Byte Order Mark, or is longer than 988 bytes is refused when the link is
    /// made. By default the Client has no user. See [`users`](Self::users) for an example.
    #[must_use]
    pub fn user(mut self, username: &str, password: &str) -> Self {
        self.user = Some((username.to_owned(), password.into()));
        self
    }

    /// Makes a Host accept every Client, without a password and without asking you.
    ///
    /// Only [`host`](Self::host) uses it. It replaces [`shared_secret`](Self::shared_secret) and
    /// [`users`](Self::users): the last of the three called wins.
    ///
    /// With none of them, every Invitation is reported as an
    /// [`Event::Invitation`](tutti_network_midi::Event::Invitation) for you to
    /// [`accept`](crate::NetworkLink::accept) or [`reject`](crate::NetworkLink::reject), so no
    /// Client gets in by default. M2-124 section 6.4 leaves the decision to the Host.
    ///
    /// # Examples
    ///
    /// See [`Builder::host`](Self::host) for an example.
    #[must_use]
    pub fn admit_all(mut self) -> Self {
        self.admit = Admit::All;
        self
    }

    /// Makes a Host accept the Clients that know `secret`.
    ///
    /// The secret is not sent: see [`secret`](Self::secret) (M2-124 sections 6.7 to 6.9). Only
    /// [`host`](Self::host) uses it, and the last of [`admit_all`](Self::admit_all), this and
    /// [`users`](Self::users) wins. See the [type's example](Self#examples).
    #[must_use]
    pub fn shared_secret(mut self, secret: &str) -> Self {
        self.admit = Admit::SharedSecret(secret.into());
        self
    }

    /// Makes a Host accept the Clients that give one of these `(username, password)` pairs.
    ///
    /// This is M2-124 section 6.10. Only [`host`](Self::host) uses it, and the last of
    /// [`admit_all`](Self::admit_all), [`shared_secret`](Self::shared_secret) and this wins. A
    /// username that is empty, contains a NUL or a leading Byte Order Mark, or is longer than 988
    /// bytes is refused when the link is made.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_network_midi_udp::Builder;
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let host = Builder::new()
    ///     .users([("ada", "lovelace"), ("grace", "hopper")])
    ///     .host("0.0.0.0:5673", EndpointIdentity::new("Studio", "HOST-1")?)?;
    /// let client = Builder::new()
    ///     .user("ada", "lovelace")
    ///     .connect("192.168.1.20:5673", EndpointIdentity::new("Laptop", "LAPTOP-1")?)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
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

    /// Sets how many Clients can have a Session with a Host at once.
    ///
    /// One more is answered with a Bye whose reason is 0x40, "Invitation Failed: too many opened
    /// sessions" (M2-124 chapter 8). Only [`host`](Self::host) uses it. The default is 16: M2-124
    /// does not specify a value.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Host is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().max_sessions(0).host("0.0.0.0:0", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "max_sessions", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions;
        self
    }

    /// Sets how many wrong answers a Host takes from a Client before refusing it.
    ///
    /// This is M2-124 section 6.7, and only [`host`](Self::host) uses it. Zero is refused when the
    /// link is made. The default is 5: M2-124 does not specify a value.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Host is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().max_auth_failures(0).host("0.0.0.0:0", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "max_auth_failures", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn max_auth_failures(mut self, failures: u8) -> Self {
        self.max_auth_failures = failures;
        self
    }

    /// Sets how long a Host waits to answer a Client's first wrong answer.
    ///
    /// Each later failure doubles the wait (M2-124 section 6.7). Only [`host`](Self::host) uses it.
    /// The default is 100 ms, the value section 6.7 suggests. It must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Host is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().auth_failure_delay(Duration::ZERO).host("0.0.0.0:0", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "auth_failure_delay", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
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
