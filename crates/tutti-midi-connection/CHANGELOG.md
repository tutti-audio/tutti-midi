# Changelog

## Unreleased

- `Ports`: the program's one link to the MIDI system, to clone for each part that needs it (`open`, `open_with`, `wait_until_ready`, `list`, `error`, `connect_input`).
- `InputConfig`, `InputConnection` and `InputEvent`: MIDI from one keyboard or from all of them, which goes on when they are unplugged and plugged in again.
