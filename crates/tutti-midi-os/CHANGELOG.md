# Changelog

## Unreleased

- The skeleton, the types and the ALSA backend: `Client`, `Builder`, `Input`, `Output`, `VirtualEndpoint`, `Port`, `Event`, `Arrival` and `Error`, listing and watching the sequencer, inputs, outputs with `send_at` through the kernel's queue, and `publish` through `snd_seq_create_ump_endpoint`. Every other target refuses `Client::open` as `Error::Unsupported`.
