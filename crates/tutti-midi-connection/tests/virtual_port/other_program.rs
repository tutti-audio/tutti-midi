//! The program that uses the published port: played by the test's MIDI system, or a copy of this
//! one over the system of the computer.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::thread;
use std::time::Duration;

use tutti_midi_connection::tutti_midi_os::testing::TestSystem;
use tutti_midi_connection::tutti_midi_os::tutti_ump::{Instant, Ump};
use tutti_midi_connection::tutti_midi_os::{OsPortIdentity, Port, SavedPort};
use tutti_midi_connection::{InputConfig, InputEvent, OutputConfig, OutputEvent, Ports};

use crate::support::{HANG_GUARD, wait_until};

/// Another program, which connects to the published ports of the program under test.
pub(crate) trait OtherProgram {
    /// Returns the `Ports` of the program under test.
    fn ports(&self) -> Ports;

    /// Returns `name`, made a name that no other run of the case has.
    fn make_unique(&self, name: &str) -> String;

    /// Connects to the port named `name`, to read it and to send to it.
    fn connect(&mut self, name: &str);

    /// Sends `packets` to the port named `name`.
    fn send(&mut self, name: &str, packets: &[Ump]);

    /// Returns the next packet that the port named `name` sent to it.
    fn next_packet(&mut self, name: &str) -> Ump;

    /// Returns what the port has sent to it by now and not yet been returned.
    fn packets_so_far(&mut self, name: &str) -> Vec<Ump>;

    /// Waits until the port named `name` is not there any more.
    fn wait_until_gone(&mut self, name: &str);

    /// Waits until what it has sent has arrived, where nothing says so.
    fn wait_for_delivery(&self) {}

    /// Gives the program under test time to read what was sent. The system keeps only so much for
    /// a program that does not read, about 200 packets on Linux, and drops the rest.
    fn let_it_read(&self) {}
}

pub(crate) struct SimulatedProgram {
    system: TestSystem,
    connected: BTreeMap<String, (Port, Receiver<(Instant, Ump)>)>,
}

impl SimulatedProgram {
    pub(crate) fn new() -> Self {
        Self {
            system: TestSystem::new(),
            connected: BTreeMap::new(),
        }
    }
}

impl OtherProgram for SimulatedProgram {
    fn ports(&self) -> Ports {
        Ports::open_with(self.system.builder()).expect("a client")
    }

    fn make_unique(&self, name: &str) -> String {
        name.to_owned()
    }

    fn connect(&mut self, name: &str) {
        let mut published = self.system.published().into_iter();
        let port = published.find(|port| port.name == name).expect("published");
        let sent = self.system.sent(&port);
        self.connected.insert(name.to_owned(), (port, sent));
    }

    fn send(&mut self, name: &str, packets: &[Ump]) {
        let (port, _) = &self.connected[name];
        assert!(self.system.receive(port, packets), "the port is there");
    }

    fn next_packet(&mut self, name: &str) -> Ump {
        let (_, sent) = &self.connected[name];
        sent.recv_timeout(HANG_GUARD).expect("a packet is sent").1
    }

    fn packets_so_far(&mut self, name: &str) -> Vec<Ump> {
        let (_, sent) = &self.connected[name];
        sent.try_iter().map(|(_, packet)| packet).collect()
    }

    fn wait_until_gone(&mut self, name: &str) {
        wait_until("the port goes", || {
            !self.system.published().iter().any(|port| port.name == name)
        });
    }
}

/// The copy of this program that uses one port.
struct OtherProcess {
    child: Child,
    commands: ChildStdin,
    lines: Receiver<String>,
}

impl OtherProcess {
    fn next_line(&self) -> String {
        self.lines
            .recv_timeout(HANG_GUARD)
            .expect("the other program says")
    }
}

impl Drop for OtherProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) struct RealProgram {
    connected: BTreeMap<String, OtherProcess>,
}

impl RealProgram {
    pub(crate) fn new() -> Self {
        Self {
            connected: BTreeMap::new(),
        }
    }
}

/// Runs the case `name` in a process of its own.
pub(crate) fn run_case_alone(name: &str) {
    let program = std::env::current_exe().expect("this program");
    let status = Command::new(program)
        .args([name, "--exact", "--ignored"])
        .status()
        .expect("it runs");
    assert!(status.success(), "{name} failed");
}

fn words(packet: Ump) -> String {
    let words: [u32; 4] = packet.into();
    words.map(|word| format!("{word:08x}")).join(" ")
}

fn parse_words(line: &str) -> Ump {
    let mut words = line
        .split(' ')
        .map(|word| u32::from_str_radix(word, 16).expect("a word"));
    Ump::masked(std::array::from_fn(|_| words.next().expect("four words")))
}

impl OtherProgram for RealProgram {
    fn ports(&self) -> Ports {
        Ports::open().expect("the MIDI system")
    }

    fn make_unique(&self, name: &str) -> String {
        format!("{name} {}", std::process::id())
    }

    fn connect(&mut self, name: &str) {
        let program = std::env::current_exe().expect("this program");
        let mut child = Command::new(program)
            .args(["--other-program", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("it runs");
        let commands = child.stdin.take().expect("piped");
        let output = child.stdout.take().expect("piped");
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        let other = OtherProcess {
            child,
            commands,
            lines,
        };
        assert_eq!(other.next_line(), "open");
        self.connected.insert(name.to_owned(), other);
    }

    fn send(&mut self, name: &str, packets: &[Ump]) {
        let other = self.connected.get_mut(name).expect("connected");
        for &packet in packets {
            writeln!(other.commands, "{}", words(packet)).expect("it reads");
        }
    }

    fn next_packet(&mut self, name: &str) -> Ump {
        let line = self.connected[name].next_line();
        parse_words(line.strip_prefix("got ").expect("a packet"))
    }

    fn packets_so_far(&mut self, name: &str) -> Vec<Ump> {
        // Time for what is on its way.
        self.wait_for_delivery();
        let lines = self.connected[name].lines.try_iter();
        lines
            .filter_map(|line| line.strip_prefix("got ").map(parse_words))
            .collect()
    }

    fn wait_until_gone(&mut self, name: &str) {
        while self.connected[name].next_line() != "gone" {}
    }

    fn wait_for_delivery(&self) {
        thread::sleep(Duration::from_millis(500));
    }

    fn let_it_read(&self) {
        thread::sleep(Duration::from_millis(20));
    }
}

/// Uses the port named `name` as another program does, until the standard input ends.
pub(crate) fn run_as_other_program(name: &str) {
    let ports = Ports::open().expect("the MIDI system");
    // The identity of the port is not known here: it is found by its name. Linux lists it as
    // "client: port", and the client has the name it was published with.
    let client = format!("{name}: ");
    let mut listed_name = None;
    wait_until("the port is listed", || {
        let mut names = ports.list().into_iter().map(|port| port.name);
        listed_name = names.find(|listed| listed == name || listed.starts_with(&client));
        listed_name.is_some()
    });
    let listed_name = listed_name.expect("it is listed");
    let saved = SavedPort::new(OsPortIdentity::Other(listed_name.clone()), listed_name);
    let (opened, openings) = mpsc::channel();
    let input_opened = opened.clone();
    let mut config = InputConfig::port(saved.clone());
    config.accepts_same_name = true;
    let _input = ports.connect_input(config, move |event| match event {
        InputEvent::Opened(_) => {
            let _ = input_opened.send(());
        }
        InputEvent::Received { packet, .. } => println!("got {}", words(packet)),
        InputEvent::Closed { .. } => println!("gone"),
        _ => {}
    });
    let mut config = OutputConfig::port(saved);
    config.accepts_same_name = true;
    let output = ports.connect_output(config, move |event| {
        if let OutputEvent::Opened(_) = event {
            let _ = opened.send(());
        }
    });
    for _ in 0..2 {
        openings.recv_timeout(HANG_GUARD).expect("it opens");
    }
    println!("open");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let now = tutti_midi_connection::web_time::Instant::now();
        match output.send_at(now, &[parse_words(&line)]) {
            // The port may be gone by now.
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(packets)) => panic!("there is no room for {packets:?}"),
        }
    }
}
