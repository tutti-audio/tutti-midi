# Changelog

## Unreleased

- `Ports`: the program's one link to the MIDI system, to clone for each part that needs it (`open`, `open_with`, `wait_until_ready`, `list`, `error`, `connect_input`).
- `InputConfig`, `InputConnection` and `InputEvent`: MIDI from one keyboard or from all of them, which goes on when they are unplugged and plugged in again.
- `Ports::connect_output`, `OutputConfig`, `OutputConnection` and `OutputEvent`: MIDI to one port, which is opened again when its device is back. What was sent before a connection is dropped still comes out, if it is due within `Builder::close_timeout`.
- An input's function may call `OutputConnection::send_at`, to pass on what a keyboard plays.
- `InputEvent::Lost` is now `InputEvent::PacketsLost`, and `InputEvent::Refused` and `OutputEvent::Refused` are `NotOpened`: elsewhere `Lost` says that a source or a device is gone, and a count of refused packets is a loss.
- `InputConnection::refused_ports` and `OutputConnection::refused_ports` are now `ports_not_opened`, after the events.
