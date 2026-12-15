# Changelog

## Unreleased

- The skeleton, the types and the ALSA backend: `Client`, `Builder`, `Input`, `Output`, `VirtualEndpoint`, `Port`, `Event`, `Arrival` and `Error`, listing and watching the sequencer, inputs, outputs with `send_at` through the kernel's queue, and `publish` through `snd_seq_create_ump_endpoint`. Every other target refuses `Client::open` as `Error::Unsupported`.
- `Output::close` waits, for at most `Builder::close_timeout`, for the packets scheduled with `send_at` to be delivered, and ends with `Error::TimedOut` at the bound; dropping an output counts what its queue still held in `unsent().lost`. `Input::close` and `VirtualEndpoint::close` return when the system has let go of the client.
- `Error::Closed` is `io::ErrorKind::BrokenPipe`, as in `tutti-network-midi-udp`.
