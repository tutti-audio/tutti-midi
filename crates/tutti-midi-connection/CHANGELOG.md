# Changelog

## Unreleased

- An output connection that is dropped right after `set_config` or `reopen` ends its notes and opens no port. Before, it could keep a port open for as long as `Ports` lived.
- `Ports::publish` and `VirtualPort`: a MIDI port of the program, which other programs see and connect to. The program sends and receives through it with input and output connections, as through any port. Its notes and pedals are ended when it is closed or dropped. Windows and web pages answer `Unsupported`. A second port of a name that the program has published is refused (`Error::NameInUse`), and an input that asks for all ports leaves the published ones out.
- A connection whose device goes while the list of ports is being followed reads as `Lost` in its `Closed`, not as `Opening`, and `Missing` follows at once.
- The crate works in a web page, where a timer of the page does the work of the thread. `PortsReady` is only awaited there, and the functions of connections need not be `Send`. `Ports`, the connections and `PortsReady` are `Send` and `Sync` there too.
- `reopen` on both connections, for an app's "try again": the ports are left and opened again, and what did not open is tried now.
- `OutputConnection::give_up`: for refused packets that the app does not send again, the connection ends what they would have ended, and nothing else.
- A note that All Notes Off or All Sound Off silenced gives its place to a new one, and a pedal that is down takes none of the 1024.
- The ends that an output sends are in the protocol that the port speaks then, also when it has come back with the other version of MIDI.
- `latency_offset` on `OutputConfig` and `InputConfig`: added to the time of what is sent, and taken from the time of what arrives. The configs are no longer `Eq` or `Hash`.
- `accepts_same_name` on `OutputConfig` and `InputConfig`, `false` unless set: while no port has the saved identity, the one port of the saved name is opened, until the saved one is back.
- `OutputConfig` and `InputConfig` take a `SavedPort`, the port's identity and name, where they took its identity: `OutputConfig::port(&port)`.
- `set_config` and `config` on both connections, to connect other ports.
- `state` on both connections, and `ConnectionState`.
- `InputEvent::Missing` and `OutputEvent::Missing`: the port that the config names is not there.
- `Ports`: the program's one link to the MIDI system, to clone for each part that needs it (`open`, `open_with`, `ready`, `list`, `error`, `connect_input`).
- `PortsReady`, from `Ports::ready`: a future that ends once the system has listed its ports, with `wait` and `wait_timeout` for a program without async. It takes the place of `Ports::wait_until_ready(timeout)`.
- `InputConfig`, `InputConnection` and `InputEvent`: MIDI from one keyboard or from all of them, which goes on when they are unplugged and plugged in again.
- `Ports::connect_output`, `OutputConfig`, `OutputConnection` and `OutputEvent`: MIDI to one port, which is opened again when its device is back. What was sent before a connection is dropped still comes out, if it is due within `Builder::close_timeout`.
- A connection's function may call every read of a connection, its own too (`state`, `open_ports` or `open_port`, `ports_not_opened`, `error`, `losses`, `config`), `set_config`, `send_at` and `release`, and may drop connections and `Ports`. `connect_input` and `connect_output` panic there. In the function of an event, the reads say what the event says.
- `InputEvent::Lost` is now `InputEvent::PacketsLost`, and `InputEvent::Refused` and `OutputEvent::Refused` are `NotOpened`: elsewhere `Lost` says that a source or a device is gone, and a count of refused packets is a loss.
- `InputConnection::refused_ports` and `OutputConnection::refused_ports` are now `ports_not_opened`, after the events.
