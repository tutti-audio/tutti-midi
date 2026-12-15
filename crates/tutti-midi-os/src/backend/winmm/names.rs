//! The names ports are shown by.
//!
//! The friendly name winmm gives is the device's, so the ports of one multi-port device share it;
//! the driver's own name for each port, cut to 31 characters, tells them apart where it differs.
//! A name is for display only: a handle and an identity never read one.

/// One port as the display rule sees it.
#[derive(Clone, Copy, Debug)]
pub(super) struct ListedPort<'a> {
    /// The name to show before ports are told apart: the friendly name, else the driver's.
    pub(super) name: &'a str,
    /// The driver's name for the port; empty or blank when it gives none.
    pub(super) driver_name: &'a str,
}

impl<'a> ListedPort<'a> {
    /// The driver's name, trimmed; `None` when it gives none.
    fn driver(&self) -> Option<&'a str> {
        let name = self.driver_name.trim();
        (!name.is_empty()).then_some(name)
    }
}

/// The names to show for `listed` ports, in list order, each distinct.
///
/// 1. A shown name that only one port has is that port's, whatever the order: it is reserved
///    before any other port is named.
/// 2. A port whose shown name is shared takes its driver name (trimmed) when it is not blank, no
///    other port (of any group) has the same one, and it is not another port's shown name.
/// 3. The remaining ports of a group take the shown name, then " 2", " 3", ... (the first not yet
///    taken), in list order.
pub(super) fn distinct(listed: &[ListedPort<'_>]) -> Vec<String> {
    let count = |name: &str| listed.iter().filter(|port| port.name == name).count();
    let mut names: Vec<Option<String>> = listed
        .iter()
        .map(|port| (count(port.name) == 1).then(|| port.name.to_owned()))
        .collect();
    for (at, port) in listed.iter().enumerate() {
        if names[at].is_some() {
            continue;
        }
        let Some(driver) = port.driver() else {
            continue;
        };
        let alone = listed
            .iter()
            .filter(|other| other.driver() == Some(driver))
            .count()
            == 1;
        let another_ports_name = listed
            .iter()
            .any(|other| other.name != port.name && other.name == driver);
        if alone && !another_ports_name {
            names[at] = Some(driver.to_owned());
        }
    }
    for (at, port) in listed.iter().enumerate() {
        if names[at].is_some() {
            continue;
        }
        let mut name = port.name.to_owned();
        let mut number = 2;
        while names.iter().flatten().any(|taken| *taken == name) {
            name = format!("{} {number}", port.name);
            number += 1;
        }
        names[at] = Some(name);
    }
    names.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests;
