# Changelog

## Unreleased

- `VoiceAllocator` with `VoiceConfig`, `Patch` and `VoiceCommand`: poly, mono and legato voice allocation with stealing, exclusive groups, sustain and sostenuto, portamento, the channel controllers, registered parameters, per-note controllers, the MIDI Tuning Standard and the Universal System Exclusive messages an instrument reads.
- `VoiceTable` and `NoteVoice`: the commands carried out on preallocated voices.
- `PerNoteState` and `NoteId`: the MIDI 2.0 per-note state, for a host that allocates no voices.
- `mpe::Sender`: MIDI 2.0 input as an MPE output's Member Channels, over MPE Profile or MPE 1.1 zones.
- `Holds`, `Controller`, `Phase`, `MasterGain`, `tuning::Capacity` and `tuning::Count`.
