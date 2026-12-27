use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use tutti_alsa::{Address, ClientId, PortId};
use tutti_ump::discovery::Protocols;
use tutti_ump::stream::Protocol;

use super::*;
use crate::port_table::PortTable;
use crate::{Event, PortDirection};

const fn address(client: u8, port: u8) -> Address {
    Address::new(ClientId::new(client).unwrap(), PortId::new(port).unwrap())
}

const fn client_id(client: u8) -> ClientId {
    ClientId::new(client).unwrap()
}

use std::collections::BTreeMap;

fn announcements_from(events: &[Notification]) -> Announcements {
    Announcements {
        events: events.to_vec(),
        any: true,
    }
}

const NOTHING: Announcements = Announcements {
    events: Vec::new(),
    any: false,
};

/// The kernel's announcements when client 5 is replaced: the old owner's port
/// and client exit, then the new owner's start and port.
const REPLUG: [Notification; 4] = [
    Notification::PortExit(address(5, 0)),
    Notification::ClientExit(client_id(5)),
    Notification::ClientStart(client_id(5)),
    Notification::PortStart(address(5, 0)),
];

/// A client 5 starting with one port.
const START: [Notification; 2] = [
    Notification::ClientStart(client_id(5)),
    Notification::PortStart(address(5, 0)),
];

/// A read after a look that finds events looks again, and the last look is the
/// one reported.
#[test]
fn a_read_that_finds_events_looks_again() {
    let looks = Cell::new(0);
    let reads = RefCell::new(VecDeque::from([announcements_from(&[]), NOTHING]));
    let listed = list_until_quiet(
        NOTHING,
        || reads.borrow_mut().pop_front().unwrap_or(NOTHING),
        || {
            looks.set(looks.get() + 1);
            Some(looks.get())
        },
    );
    assert_eq!((listed.seen, looks.get(), listed.quiet), (Some(2), 2, true));
}

#[test]
fn events_read_after_a_look_are_kept() {
    let reads = RefCell::new(VecDeque::from([
        announcements_from(&[Notification::PortStart(address(7, 0))]),
        NOTHING,
    ]));
    let listed = list_until_quiet(
        announcements_from(&[Notification::ClientStart(client_id(6))]),
        || reads.borrow_mut().pop_front().unwrap_or(NOTHING),
        || Some(()),
    );
    assert_eq!(
        listed.events,
        [
            Notification::ClientStart(client_id(6)),
            Notification::PortStart(address(7, 0))
        ]
    );
}

#[test]
fn a_sequencer_that_never_quiets_ends_the_relooking() {
    let looks = Cell::new(0);
    let listed = list_until_quiet(
        NOTHING,
        || announcements_from(&[]),
        || {
            looks.set(looks.get() + 1);
            Some(looks.get())
        },
    );
    assert_eq!((listed.seen, listed.quiet), (Some(MAX_RELOOKS + 1), false));
}

/// A look that fails is not a look: the read is not taken for it, and the next
/// try is.
#[test]
fn a_look_that_fails_is_retried_and_is_not_a_look() {
    let failures = Cell::new(2);
    let reads = Cell::new(0);
    let listed = list_until_quiet(
        announcements_from(&[]),
        || {
            reads.set(reads.get() + 1);
            NOTHING
        },
        || {
            if failures.get() > 0 {
                failures.set(failures.get() - 1);
                None
            } else {
                Some(())
            }
        },
    );
    assert!(listed.seen.is_some() && listed.quiet);
    assert_eq!(reads.get(), 1, "one read, after the look that worked");
}

/// A failed read is not a quiet one.
#[test]
fn a_failed_read_is_not_quiet() {
    let mut found = Announcements::default();
    found.record_failure();
    assert!(found.any);
    let looks = Cell::new(0);
    let reads = RefCell::new(VecDeque::from([{
        let mut announcements = Announcements::default();
        announcements.record_failure();
        announcements
    }]));
    list_until_quiet(
        NOTHING,
        || reads.borrow_mut().pop_front().unwrap_or(NOTHING),
        || {
            looks.set(looks.get() + 1);
            Some(())
        },
    );
    assert_eq!(looks.get(), 2);
}

/// The sequencer: one ordered announce port, and the clients.
struct Model {
    stream: RefCell<Vec<Notification>>,
    present: RefCell<Vec<Port>>,
    /// Looks that fail, as a listing cut short by a query error does.
    failing: Cell<usize>,
    /// Whether every read finds something, as a sequencer that never quiets.
    storm: Cell<bool>,
}

impl Model {
    /// A read of the announce port.
    fn read_announcements(&self) -> Announcements {
        let events = self.stream.take();
        Announcements {
            any: !events.is_empty() || self.storm.get(),
            events,
        }
    }

    fn list_ports(&self) -> Option<Vec<Port>> {
        if self.failing.get() > 0 {
            self.failing.set(self.failing.get() - 1);
            return None;
        }
        Some(self.present.borrow().clone())
    }
}

/// A `PortReports` whose reports a `PortTable` takes, as the thread does, and the events the table
/// gave that the test has not read yet, and the model.
struct World {
    table: PortTable,
    /// What the table said, as `("added" | "removed", name)`.
    events: Vec<(&'static str, String)>,
    names: BTreeMap<crate::PortId, String>,
    reports: PortReports,
    model: Model,
}

impl World {
    /// Client 5 is the port `name`, and `queued` is in the announce port before the first look.
    fn new(name: &str, queued: &[Notification]) -> Self {
        Self::with_failures(name, queued, 0)
    }

    /// As [`new`](Self::new), the first `failing` looks of which fail.
    fn with_failures(name: &str, queued: &[Notification], failing: usize) -> Self {
        let model = Model {
            stream: RefCell::new(queued.to_vec()),
            present: RefCell::new(Self::device(name)),
            failing: Cell::new(failing),
            storm: Cell::new(false),
        };
        let mut world = Self {
            table: PortTable::default(),
            events: Vec::new(),
            names: BTreeMap::new(),
            reports: PortReports::default(),
            model,
        };
        let seeded = world.reports.first_report(
            || world.model.read_announcements(),
            || world.model.list_ports(),
        );
        if let Some(report) = seeded {
            world.apply(report);
        }
        // What the first listing reports is the list there already was, not a change.
        world.events.clear();
        world
    }

    /// The table takes a report, as the thread has it do.
    fn apply(&mut self, report: Listing) {
        let replaced = report.replaced;
        for event in self.table.update(report.ports, |id| replaced.contains(&id)) {
            match event {
                Event::Present(port) => {
                    self.names.insert(port.id, port.name.clone());
                    self.events.push(("added", port.name));
                }
                Event::Gone(id) => self.events.push(("removed", self.names[&id].clone())),
                Event::Ready => {}
            }
        }
        // Ready is the table's, not this test's.
        self.table.finish_listing();
    }

    /// The port `name` on client 5.
    fn device(name: &str) -> Vec<Port> {
        Self::device_on(5, name)
    }

    /// The port `name` on `client`.
    fn device_on(client: u8, name: &str) -> Vec<Port> {
        vec![Port {
            id: port_id(address(client, 0)),
            identity: OsPortIdentity::alsa(name, "port"),
            name: name.to_owned(),
            direction: PortDirection::Input,
            protocols: Some(Protocols::Midi1),
            protocol: Some(Protocol::Midi1),
            endpoint: None,
        }]
    }

    /// One wake. `first` is what the wake read; `race` runs inside the first look, as clients
    /// starting and exiting while the announce client lists.
    fn wake(&mut self, first: Announcements, race: impl FnOnce(&Model)) {
        let race = RefCell::new(Some(race));
        let model = &self.model;
        let list_ports = || {
            if let Some(race) = race.borrow_mut().take() {
                race(model);
            }
            model.list_ports()
        };
        let report = self
            .reports
            .next_report(first, || model.read_announcements(), list_ports);
        if let Some(report) = report {
            self.apply(report);
        }
    }

    /// A wake for want of an announcement, as the retry timer makes.
    fn timeout_wake(&mut self) {
        self.wake(Announcements::default(), |_| {});
    }

    /// A wake that reads what the port holds.
    fn wake_on_queue(&mut self) {
        let first = self.model.read_announcements();
        self.wake(first, |_| {});
    }

    /// The events since the last call.
    fn take_events(&mut self) -> Vec<(&'static str, String)> {
        std::mem::take(&mut self.events)
    }
}

fn pair(gone: &str, came: &str) -> Vec<(&'static str, String)> {
    vec![("removed", gone.into()), ("added", came.into())]
}

fn concat(
    first: Vec<(&'static str, String)>,
    second: Vec<(&'static str, String)>,
) -> Vec<(&'static str, String)> {
    first.into_iter().chain(second).collect()
}

/// Client 5 was device "One"; it exits and client 5 is taken by "Two" while the
/// announce is looking, so the look shows "Two" and the announcements are still
/// unread. The device is removed once and added once, and the announcements read
/// in the next round do not take "Two" away again.
#[test]
fn an_exit_read_after_the_look_that_shows_its_successor_is_not_counted_against_it() {
    let mut world = World::new("One", &[]);
    world.wake(announcements_from(&[]), |m| {
        m.stream.borrow_mut().extend(REPLUG);
        *m.present.borrow_mut() = World::device("Two");
    });
    world.wake_on_queue();
    assert_eq!(world.take_events(), pair("One", "Two"));
    assert_eq!(world.table.ports().len(), 1);
}

/// The old owner's `CLIENT_EXIT` is posted after the lock drops, so it can be
/// read after the new owner's start. Nor does the old owner's late change
/// matter. Neither is a start.
#[test]
fn late_exits_and_changes_of_an_old_owner_are_nothing() {
    let mut world = World::new("One", &[]);
    world.wake(announcements_from(&[]), |m| {
        m.stream.borrow_mut().extend(START);
        *m.present.borrow_mut() = World::device("Two");
    });
    for late in [
        Notification::ClientExit(client_id(5)),
        Notification::ClientChange(client_id(5)),
        Notification::PortExit(address(5, 0)),
        Notification::PortChange(address(5, 0)),
    ] {
        world.wake(announcements_from(&[late]), |_| {});
    }
    assert_eq!(world.take_events(), pair("One", "Two"));
}

/// An identical device that takes the number is a new device each time.
#[test]
fn an_identical_replug_is_removed_then_added_each_time() {
    let mut world = World::new("One", &[]);
    for _ in 0..2 {
        world.wake(announcements_from(&REPLUG), |_| {});
    }
    assert_eq!(
        world.take_events(),
        concat(pair("One", "One"), pair("One", "One"))
    );
}

/// A rename whose change announcement was lost in an overrun is only an
/// identity change, and nothing is left behind by it: a later replug of an
/// identical device is reported.
#[test]
fn a_rename_lost_in_an_overrun_does_not_hide_a_later_replug() {
    let mut world = World::new("One", &[]);
    world.wake(announcements_from(&[]), |m| {
        *m.present.borrow_mut() = World::device("Renamed")
    });
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(
        world.take_events(),
        concat(pair("One", "Renamed"), pair("Renamed", "Renamed"))
    );
}

/// Renamed twice, with its changes read at their own time: no state outlives
/// the renames, and a replug after them is reported.
#[test]
fn renamed_twice_then_replugged() {
    let mut world = World::new("One", &[]);
    for name in ["Two", "Three"] {
        world.wake(
            announcements_from(&[Notification::ClientChange(client_id(5))]),
            |m| *m.present.borrow_mut() = World::device(name),
        );
    }
    world.wake(announcements_from(&REPLUG), |_| {});
    let mut expected = pair("One", "Two");
    expected.extend(pair("Two", "Three"));
    expected.extend(pair("Three", "Three"));
    assert_eq!(world.take_events(), expected);
}

/// One to Two to Three between two looks: the look shows Three, and One is
/// removed and Three added once.
#[test]
fn a_number_taken_twice_between_looks_is_one_replacement() {
    let mut world = World::new("One", &[]);
    world.wake(announcements_from(&REPLUG), |m| {
        m.stream.borrow_mut().extend(REPLUG);
        *m.present.borrow_mut() = World::device("Three");
    });
    assert_eq!(world.take_events(), pair("One", "Three"));
}

/// A port made again on a client that lives is a new owner of its id:
/// removed and added, which closes a port kept open on the old one.
#[test]
fn a_port_made_again_on_a_live_client_is_a_new_occupant() {
    let mut world = World::new("One", &[]);
    world.wake(
        announcements_from(&[
            Notification::PortExit(address(5, 0)),
            Notification::PortStart(address(5, 0)),
        ]),
        |_| {},
    );
    assert_eq!(world.take_events(), pair("One", "One"));
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), pair("One", "One"));
}

/// The look shows a new, identical client whose start is queued but not yet
/// read when the look is taken: the read that follows the look finds it, and the
/// replacement is reported by that wake.
#[test]
fn a_look_that_sees_a_new_client_before_its_start_is_read_reports_it() {
    let mut world = World::new("One", &[]);
    world.wake(
        announcements_from(&[
            Notification::PortExit(address(5, 0)),
            Notification::ClientExit(client_id(5)),
        ]),
        |m| {
            m.stream.borrow_mut().extend(START);
        },
    );
    assert_eq!(world.take_events(), pair("One", "One"));
}

/// A device whose start is still in the port when the first look is taken is
/// the device that look lists: its start is not a new owner.
#[test]
fn a_seeded_devices_queued_start_is_its_own() {
    let mut world = World::new("One", &START);
    world.wake_on_queue();
    assert_eq!(world.take_events(), Vec::new());
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), pair("One", "One"));
}

/// When a list_until_quiet does not quiet, the own start of an id it lists first may
/// not be read yet. The id is start_unread: the first start read for it is its
/// own, and the port start that follows its client's start is the same owner's.
#[test]
fn a_start_read_late_for_an_unconfirmed_id_is_its_own() {
    let mut world = World::new("One", &[]);
    world.model.storm.set(true);
    world.wake(announcements_from(&[]), |m| {
        m.present.borrow_mut().extend(World::device_on(6, "Two"));
    });
    world.model.storm.set(false);
    assert_eq!(world.take_events(), vec![("added", "Two".to_string())]);
    world.wake(
        announcements_from(&[
            Notification::ClientStart(client_id(6)),
            Notification::PortStart(address(6, 0)),
        ]),
        |_| {},
    );
    assert_eq!(world.take_events(), Vec::new());
    world.wake(
        announcements_from(&[
            Notification::PortExit(address(6, 0)),
            Notification::ClientExit(client_id(6)),
            Notification::ClientStart(client_id(6)),
            Notification::PortStart(address(6, 0)),
        ]),
        |_| {},
    );
    assert_eq!(world.take_events(), pair("Two", "Two"));
}

/// A list_until_quiet that does not quiet (other clients keep announcing) says nothing
/// about an id already reported: its start was read, so a start read next is
/// a new owner and is reported.
#[test]
fn a_look_that_never_quiets_does_not_hide_a_replug() {
    let mut world = World::new("One", &[]);
    world.model.storm.set(true);
    world.wake(announcements_from(&[]), |_| {});
    world.model.storm.set(false);
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), pair("One", "One"));
}

/// A start lost in an overrun cannot be known, so an identical replug inside the
/// overrun window is the one thing missed; the replug after it is reported.
#[test]
fn after_an_overrun_the_next_replug_is_reported() {
    let mut world = World::new("One", &[]);
    world.wake(announcements_from(&[]), |_| {});
    assert_eq!(
        world.take_events(),
        Vec::new(),
        "the lost start is the one limit"
    );
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), pair("One", "One"));
}

/// A look cut short is not reported: the devices it omits are not removed. The
/// announcements read meanwhile are kept for the next look.
#[test]
fn a_look_that_never_succeeds_reports_nothing_and_keeps_the_starts() {
    let mut world = World::new("One", &[]);
    world.model.failing.set(100);
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), Vec::new());
    world.model.failing.set(0);
    world.wake(announcements_from(&[]), |_| {});
    assert_eq!(world.take_events(), pair("One", "One"));
    let listed: Listed<()> = list_until_quiet(NOTHING, || NOTHING, || None);
    assert!(listed.seen.is_none(), "no look succeeded");
    assert!(!listed.quiet, "and no read followed one");
}

/// A look that fails once is retried within the wake, and reports as if it had
/// not.
#[test]
fn a_look_that_fails_once_costs_nothing() {
    let mut world = World::new("One", &[]);
    world.model.failing.set(1);
    world.wake(
        announcements_from(&[Notification::PortChange(address(5, 0))]),
        |_| {},
    );
    assert_eq!(world.take_events(), Vec::new());
}

/// A new port is visible (`snd_seq_insert_port`) before its `PORT_START` is
/// posted, so a look lists a device whose own port start is read by a later
/// wake. That start is the port's own, not a port made again.
#[test]
fn a_new_port_listed_before_its_start_is_posted_is_not_made_again() {
    let mut world = World::new("One", &[]);
    world.wake(
        announcements_from(&[Notification::ClientStart(client_id(6))]),
        |m| {
            m.present.borrow_mut().extend(World::device_on(6, "Two"));
        },
    );
    assert_eq!(world.take_events(), vec![("added", "Two".to_string())]);
    world.wake(
        announcements_from(&[Notification::PortStart(address(6, 0))]),
        |_| {},
    );
    assert_eq!(world.take_events(), Vec::new());
    // The start was its own; the next one is a port made again.
    world.wake(
        announcements_from(&[
            Notification::PortExit(address(6, 0)),
            Notification::PortStart(address(6, 0)),
        ]),
        |_| {},
    );
    assert_eq!(world.take_events(), pair("Two", "Two"));
}

/// The own start can come several wakes after the port is listed.
#[test]
fn a_port_start_still_to_come_survives_other_wakes() {
    let mut world = World::new("One", &[]);
    world.wake(
        announcements_from(&[Notification::ClientStart(client_id(6))]),
        |m| {
            m.present.borrow_mut().extend(World::device_on(6, "Two"));
        },
    );
    world.take_events();
    for other in [
        Notification::PortChange(address(6, 0)),
        Notification::ClientChange(client_id(6)),
    ] {
        world.wake(announcements_from(&[other]), |_| {});
    }
    world.wake(
        announcements_from(&[Notification::PortStart(address(6, 0))]),
        |_| {},
    );
    assert_eq!(world.take_events(), Vec::new());
}

/// An identical client takes the number and its port is listed before its
/// `PORT_START` is posted: the client's start already replaced the id, and
/// the port start after it is that owner's own.
#[test]
fn a_replug_listed_before_its_port_start_is_not_made_again() {
    let mut world = World::new("One", &[]);
    world.wake(
        announcements_from(&[
            Notification::PortExit(address(5, 0)),
            Notification::ClientExit(client_id(5)),
            Notification::ClientStart(client_id(5)),
        ]),
        |_| {},
    );
    assert_eq!(world.take_events(), pair("One", "One"));
    world.wake(
        announcements_from(&[Notification::PortStart(address(5, 0))]),
        |_| {},
    );
    assert_eq!(world.take_events(), Vec::new());
}

/// The announcements of an unplug are read, then every look fails: the announce client
/// has nothing to wait on, so it asks to be woken again, and the removal is
/// reported by that wake and not by some other announcement.
#[test]
fn a_removal_read_while_every_look_fails_is_reported_by_the_retry() {
    let mut world = World::new("One", &[]);
    world.model.failing.set(1000);
    world.wake(
        announcements_from(&[
            Notification::PortExit(address(5, 0)),
            Notification::ClientExit(client_id(5)),
        ]),
        |m| {
            m.present.borrow_mut().clear();
        },
    );
    assert_eq!(world.take_events(), Vec::new());
    assert!(world.reports.retry_after().is_some());
    world.model.failing.set(0);
    world.timeout_wake();
    assert_eq!(world.take_events(), vec![("removed", "One".to_string())]);
    assert!(
        world.reports.retry_after().is_none(),
        "a look ends the retries"
    );
}

#[test]
fn the_retry_backs_off_to_a_second() {
    use std::time::Duration;
    let delay_millis = |count| backoff(count).as_millis();
    assert_eq!(
        (delay_millis(1), delay_millis(2), delay_millis(3)),
        (10, 20, 40)
    );
    assert_eq!(
        (delay_millis(8), delay_millis(9), delay_millis(u32::MAX)),
        (1000, 1000, 1000)
    );
    assert!(backoff(1) < Duration::from_secs(1));
}

/// A first look that fails is retried; until one is whole nothing is listed.
#[test]
fn a_first_look_that_fails_is_retried() {
    let mut world = World::with_failures("One", &[], 1000);
    assert!(world.table.ports().is_empty());
    assert!(world.reports.retry_after().is_some());
    world.model.failing.set(0);
    world.timeout_wake();
    assert_eq!(world.take_events(), vec![("added", "One".to_string())]);
    assert!(world.reports.retry_after().is_none());
}

/// Announcements kept while no look succeeds are bounded; past the bound they are
/// dropped as an overrun drops them, and the next look is the truth.
#[test]
fn pending_announcements_are_bounded() {
    let mut world = World::new("One", &[]);
    world.model.failing.set(10_000);
    world.wake(
        announcements_from(&[Notification::PortChange(address(5, 0)); 3]),
        |_| {},
    );
    assert_eq!(world.reports.pending.len(), 3);
    world.wake(
        announcements_from(&vec![
            Notification::PortChange(address(5, 0));
            MAX_PENDING + 1
        ]),
        |_| {},
    );
    assert!(world.reports.pending.is_empty());
    world.model.failing.set(0);
    world.timeout_wake();
    assert_eq!(world.take_events(), Vec::new());
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), pair("One", "One"));
}

#[test]
fn a_read_stops_at_its_cap() {
    let read_of_length = |length| Announcements {
        events: vec![Notification::PortChange(address(5, 0)); length],
        any: true,
    };
    assert!(!read_of_length(MAX_ANNOUNCEMENTS_READ - 1).is_full());
    assert!(read_of_length(MAX_ANNOUNCEMENTS_READ).is_full());
}

/// A look that did not quiet can list a new owner on a reported id whose
/// client start is still unread; the wake that reads it is not a second
/// replacement.
#[test]
fn a_new_occupant_listed_by_a_look_that_did_not_quiet_has_its_start_still_to_come() {
    let mut world = World::new("One", &[]);
    world.model.storm.set(true);
    world.wake(announcements_from(&[]), |m| {
        *m.present.borrow_mut() = World::device("Two")
    });
    world.model.storm.set(false);
    assert_eq!(world.take_events(), pair("One", "Two"));
    world.wake(announcements_from(&START), |_| {});
    assert_eq!(world.take_events(), Vec::new());
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), pair("Two", "Two"));
}

/// A rename read in a look that did not quiet is a change of the owner whose
/// start was read: the old client exits and an identical one takes the number,
/// and the new start is a new owner, reported removed and added, whether the
/// rename's change is read in the same wake as the replug or before it.
#[test]
fn a_rename_listed_by_a_look_that_did_not_quiet_does_not_hide_a_replug() {
    for changes_first in [false, true] {
        let mut world = World::new("One", &[]);
        world.model.storm.set(true);
        world.wake(announcements_from(&[]), |m| {
            *m.present.borrow_mut() = World::device("Renamed")
        });
        world.model.storm.set(false);
        assert_eq!(world.take_events(), pair("One", "Renamed"));
        if changes_first {
            world.wake(
                announcements_from(&[Notification::ClientChange(client_id(5))]),
                |_| {},
            );
            world.wake(announcements_from(&REPLUG), |_| {});
        } else {
            let mut announced = vec![Notification::ClientChange(client_id(5))];
            announced.extend(REPLUG);
            world.wake(announcements_from(&announced), |_| {});
        }
        assert_eq!(world.take_events(), pair("Renamed", "Renamed"));
    }
}

/// Wakes `world` as a non-quiet look that lists client 5 as `name` and reads
/// `first`, then reads `rest`; returns after the quiet wake.
fn non_quiet_rename(world: &mut World, name: &str, first: &[Notification], rest: &[Notification]) {
    world.model.storm.set(true);
    world.wake(announcements_from(first), |m| {
        *m.present.borrow_mut() = World::device(name)
    });
    world.model.storm.set(false);
    world.wake(announcements_from(rest), |_| {});
}

/// The rename's change read in the same wake as the look that lists it is
/// already the verdict: the next start is a replug.
#[test]
fn a_change_read_with_the_look_that_lists_the_rename_is_a_rename() {
    let mut world = World::new("One", &[]);
    non_quiet_rename(
        &mut world,
        "Renamed",
        &[Notification::ClientChange(client_id(5))],
        &REPLUG,
    );
    assert_eq!(
        world.take_events(),
        concat(pair("One", "Renamed"), pair("Renamed", "Renamed"))
    );
}

/// A port's change is the rename of that port's device.
#[test]
fn a_port_change_is_a_rename() {
    let mut world = World::new("One", &[]);
    non_quiet_rename(
        &mut world,
        "Renamed",
        &[Notification::PortChange(address(5, 0))],
        &REPLUG,
    );
    assert_eq!(
        world.take_events(),
        concat(pair("One", "Renamed"), pair("Renamed", "Renamed"))
    );
}

/// A new owner listed by a look that did not quiet: the exit of the old
/// owner's port tells it, so a change read after it (the new owner's, or the old
/// one's late) is no rename, and the start that follows is the owner's own.
#[test]
fn a_port_exit_read_for_an_undecided_id_is_a_new_occupant() {
    let mut world = World::new("One", &[]);
    world.model.storm.set(true);
    world.wake(announcements_from(&[]), |m| {
        *m.present.borrow_mut() = World::device("Two")
    });
    world.wake(
        announcements_from(&[
            Notification::PortExit(address(5, 0)),
            Notification::ClientChange(client_id(5)),
        ]),
        |_| {},
    );
    world.model.storm.set(false);
    world.wake(announcements_from(&START), |_| {});
    assert_eq!(world.take_events(), pair("One", "Two"));
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(world.take_events(), pair("Two", "Two"));
}

/// A quiet look says the start of every listed client was read: an id left
/// renamed_or_replaced by an earlier look is decided, and a replug is reported.
#[test]
fn a_quiet_look_decides_an_undecided_id() {
    let mut world = World::new("One", &[]);
    world.model.storm.set(true);
    world.wake(announcements_from(&[]), |m| {
        *m.present.borrow_mut() = World::device("Renamed")
    });
    world.model.storm.set(false);
    world.wake(announcements_from(&[]), |_| {});
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(
        world.take_events(),
        concat(pair("One", "Renamed"), pair("Renamed", "Renamed"))
    );
}

/// A change read for an earlier rename cannot be change_of from the rename of the
/// identity the look lists: a rename and a replug to "Three" that happen before
/// the look, with only the first change read, is taken for a rename, and the
/// start read next is reported again. The error is a second pair, never a miss.
#[test]
fn a_replug_listed_after_a_read_change_is_reported_again_by_its_start() {
    let mut world = World::new("One", &[]);
    non_quiet_rename(
        &mut world,
        "Three",
        &[Notification::ClientChange(client_id(5))],
        &REPLUG,
    );
    assert_eq!(
        world.take_events(),
        concat(pair("One", "Three"), pair("Three", "Three"))
    );
}

/// A port's change read in a wake after the look that lists the rename decides
/// it, as a client's does.
#[test]
fn a_port_change_read_after_the_look_decides_the_rename() {
    let mut world = World::new("One", &[]);
    world.model.storm.set(true);
    world.wake(announcements_from(&[]), |m| {
        *m.present.borrow_mut() = World::device("Renamed")
    });
    world.wake(
        announcements_from(&[Notification::PortChange(address(5, 0))]),
        |_| {},
    );
    world.model.storm.set(false);
    world.wake(announcements_from(&REPLUG), |_| {});
    assert_eq!(
        world.take_events(),
        concat(pair("One", "Renamed"), pair("Renamed", "Renamed"))
    );
}

/// The exit of the old owner's port read before a change in the wake that lists
/// the new owner tells a replacement, not a rename: the start read next is
/// the owner's own.
#[test]
fn a_port_exit_read_before_a_change_with_the_look_is_a_replacement() {
    let mut world = World::new("One", &[]);
    non_quiet_rename(
        &mut world,
        "Two",
        &[
            Notification::PortExit(address(5, 0)),
            Notification::ClientChange(client_id(5)),
        ],
        &START,
    );
    assert_eq!(world.take_events(), pair("One", "Two"));
}

/// A replacement a look lists after a rename, whose port exit was read, is not
/// made a rename by a change read after it.
#[test]
fn a_replacement_listed_after_a_rename_is_not_taken_for_one() {
    let mut world = World::new("One", &[]);
    non_quiet_rename(&mut world, "Renamed", &[], &[]);
    world.model.storm.set(true);
    world.wake(
        announcements_from(&[Notification::PortExit(address(5, 0))]),
        |m| *m.present.borrow_mut() = World::device("Two"),
    );
    world.wake(
        announcements_from(&[Notification::ClientChange(client_id(5))]),
        |_| {},
    );
    world.model.storm.set(false);
    world.wake(announcements_from(&START), |_| {});
    assert_eq!(
        world.take_events(),
        concat(pair("One", "Renamed"), pair("Renamed", "Two"))
    );
}
