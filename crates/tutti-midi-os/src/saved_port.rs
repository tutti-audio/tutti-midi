//! [`SavedPort`]: a port that the user chose, kept to find it again.

use crate::{OsPortIdentity, Port, PortDirection};

/// The port that the user chose, as a program saves it to find it again, also after a restart.
///
/// The [identity](Port::identity) finds the same device as far as the system can tell it apart.
/// The name finds it where the system has given it another identity, as it can when the device
/// moves to another socket. A port that the program
/// [publishes](OsPortIdentity::Published) is found by its identity alone, and is never taken for
/// a device of the same name, nor a device for it.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::{OsPortIdentity, Port, PortDirection, PortId, PortMatch, SavedPort};
///
/// let keys = |id: u64, client: &str| {
///     let identity = OsPortIdentity::alsa(client, "MIDI 1");
///     Port::new(PortId::from(id), identity, "Keys", PortDirection::Input)
/// };
/// let chosen = keys(1, "Keys 20");
/// let saved = SavedPort::from(&chosen);
///
/// // It has come back under another identity.
/// let ports = [keys(2, "Keys 24")];
/// let found = saved.find(&ports, PortDirection::Input);
/// assert_eq!(found, Some(PortMatch::SameName(&ports[0])));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SavedPort {
    /// The port's [identity](Port::identity).
    pub identity: OsPortIdentity,
    /// The port's [name](Port::name).
    pub name: String,
}

/// What [`SavedPort::find`] finds.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortMatch<'a> {
    /// A port with the saved identity. Of several, as equal devices can have on Linux, the first.
    Exact(&'a Port),
    /// No port has the saved identity, and one has the saved name.
    SameName(&'a Port),
    /// No port has the saved identity, and two or more have the saved name, in the order of the
    /// list. The user has to say which.
    Ambiguous(Vec<&'a Port>),
}

impl SavedPort {
    /// Saves a port by its identity and its name.
    #[must_use]
    pub fn new(identity: OsPortIdentity, name: impl Into<String>) -> Self {
        Self {
            identity,
            name: name.into(),
        }
    }

    /// Returns which of `ports` this is, among those that go the way of `direction`: an
    /// [`Input`](PortDirection::Input) is also a bidirectional port, and so is an
    /// [`Output`](PortDirection::Output). Returns `None` if none of them has the identity or the
    /// name.
    #[must_use]
    pub fn find<'a>(&self, ports: &'a [Port], direction: PortDirection) -> Option<PortMatch<'a>> {
        let goes_that_way = |port: &&Port| {
            (!direction.is_input() || port.direction.is_input())
                && (!direction.is_output() || port.direction.is_output())
        };
        let candidates = ports.iter().filter(goes_that_way);
        if let Some(port) = candidates.clone().find(|p| p.identity == self.identity) {
            return Some(PortMatch::Exact(port));
        }
        let is_published =
            |identity: &OsPortIdentity| matches!(identity, OsPortIdentity::Published(_));
        let is_published_one = is_published(&self.identity);
        let mut candidates = candidates.filter(|port| {
            port.name == self.name && !is_published_one && !is_published(&port.identity)
        });
        let first = candidates.next()?;
        let mut others = candidates.peekable();
        Some(if others.peek().is_none() {
            PortMatch::SameName(first)
        } else {
            PortMatch::Ambiguous(std::iter::once(first).chain(others).collect())
        })
    }
}

impl From<&Port> for SavedPort {
    fn from(port: &Port) -> Self {
        Self::new(port.identity.clone(), port.name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PortId;

    fn port(number: u8, name: &str, direction: PortDirection) -> Port {
        let identity = OsPortIdentity::Other(number.to_string());
        Port::new(PortId::from(u64::from(number)), identity, name, direction)
    }

    fn saved(number: u8, name: &str) -> SavedPort {
        SavedPort::from(&port(number, name, PortDirection::Input))
    }

    #[test]
    fn the_identity_wins_over_the_name() {
        let ports = [
            port(1, "Keys", PortDirection::Input),
            port(2, "Renamed", PortDirection::Input),
        ];
        let found = saved(2, "Keys").find(&ports, PortDirection::Input);
        assert_eq!(found, Some(PortMatch::Exact(&ports[1])));
    }

    #[test]
    fn the_first_of_equal_identities_is_exact() {
        let mut second = port(1, "Second", PortDirection::Input);
        second.id = PortId::from(2);
        let ports = [port(1, "First", PortDirection::Input), second];
        let found = saved(1, "Second").find(&ports, PortDirection::Input);
        assert_eq!(found, Some(PortMatch::Exact(&ports[0])));
    }

    #[test]
    fn a_published_port_is_not_found_by_its_name() {
        let mut published = port(1, "Synth", PortDirection::Bidirectional);
        published.identity = OsPortIdentity::Published("Synth".into());
        let device = port(2, "Synth", PortDirection::Input);
        // Neither stands in for the other.
        let ports = [published.clone()];
        let found = SavedPort::from(&device).find(&ports, PortDirection::Input);
        assert_eq!(found, None);
        let ports = [device];
        let found = SavedPort::from(&published).find(&ports, PortDirection::Input);
        assert_eq!(found, None);
    }

    #[test]
    fn one_of_the_name_is_taken_and_two_are_not() {
        let ports = [
            port(1, "Pad", PortDirection::Input),
            port(2, "Keys", PortDirection::Input),
            port(3, "Keys", PortDirection::Input),
        ];
        let saved_keys = saved(9, "Keys");
        let one = saved_keys.find(&ports[..2], PortDirection::Input);
        assert_eq!(one, Some(PortMatch::SameName(&ports[1])));
        let two = saved_keys.find(&ports, PortDirection::Input);
        let both = vec![&ports[1], &ports[2]];
        assert_eq!(two, Some(PortMatch::Ambiguous(both)));
        let none = saved(9, "Synth").find(&ports, PortDirection::Input);
        assert_eq!(none, None);
    }

    #[test]
    fn only_ports_that_go_that_way_are_looked_at() {
        let ports = [
            port(1, "Keys", PortDirection::Output),
            port(2, "Keys", PortDirection::Bidirectional),
        ];
        let input = saved(1, "Keys").find(&ports, PortDirection::Input);
        assert_eq!(input, Some(PortMatch::SameName(&ports[1])));
        let output = saved(1, "Keys").find(&ports, PortDirection::Output);
        assert_eq!(output, Some(PortMatch::Exact(&ports[0])));
        let both = saved(1, "Keys").find(&ports, PortDirection::Bidirectional);
        assert_eq!(both, Some(PortMatch::SameName(&ports[1])));
    }
}
