# Changelog

## Unreleased

- `Clock`: the program clock as microseconds since an origin, as a `tutti_ump::Instant` (`new`, `now`, `to_instant`, and back with `to_reading`).
- `Schedule<P>` and `Entry<P>`: the UMP packets that wait for their time, earliest first, bounded by a capacity in packets, with a tag of the caller's choosing on each entry (`new`, `push`, `deadline`, `take_due`, `clear`, `remaining_capacity`, `len`, `is_empty`). These are the copies that `tutti-midi-os` and `tutti-network-midi-udp` each kept.
