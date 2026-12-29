# Changelog

## Unreleased

- A link whose thread has failed has no Session: `state`, `remote`, `sessions` and `session_count` say so, where they kept what was last there, and each peer is sent one Bye.
- Unset settings are the defaults of `tutti_network_midi` (`SessionConfig`, `EventCapacity`, `AuthThrottle`, `HostConfig`), and `Role` is built on its `Endpoint`. A UDP packet longer than `MAX_RECEIVED_PACKET_SIZE` is refused whole and counted in `losses`.
- `Error::Endpoint` of a peer that does not support UMP Data (`SendError::NotSupportedByPeer`) says so, and converts to `io::ErrorKind::Unsupported`.
- `Builder::max_auth_failure_delay`, `Builder::auth_failure_lifetime` and `Builder::tracked_auth_peers`, the rest of a Host's `AuthThrottle`.
- `NetworkLink` for a Client or a Host over a UDP socket the link binds, `Builder`, `Arrival`, `Role`, the `mdns` module (`Advertisement`, `Browser`, `FoundHost`, `HostEvent`), `OsNonceSource` and `Error`. The link starts one thread, joined by `close` and on drop.
- The queue of events ranks `Ump` and `Nak` lowest, the events that report a change of a Session next, and `SessionReset` and `UmpDataLost` highest (`Event::may_leave_hanging_notes`): a full queue replaces the lowest-ranked oldest event, and never evicts one of the highest rank for a lower one.
- A Client that gives up a pending Invitation sends a Bye whose reason is Invitation Canceled (0x80, M2-124 section 6.4), not Power Down.
- A read the operating system cuts short (`Interrupted`) no longer ends the link. The UDP packets discarded after a socket error count in `refused_sends`, and the packets of `send_at` still scheduled when the link ends count in `unsent`. A second `close` waits for the thread the first is joining. A closed link answers the Bye and the Ping of a peer it has no Session with.
- `mdns::FoundHost` keeps the scope id of an IPv6 link-local address, and is built with `TryFrom<&ResolvedService>`.
- `Builder::max_wait` and `Builder::min_wait`; `Role` carries `Send` and `'static`; `tutti_units` is re-exported. The defaults of the repeat delay, the idle interval and the Retransmit Request delay are `RepeatDelay::MIN_RECOMMENDED` (M2-124 section 6.2), `IdleInterval::MAX` (section 7.2.1) and `RetransmitRequestDelay::EXAMPLE` (section 7.2.3).
- The module `udp` is `link`.
- A link that is closing gives every UDP packet to its endpoint: `tutti_network_midi::Host::stop_inviting` keeps a Host from opening a Session, and `Client::close` gives Invitation Canceled for a pending Invitation, where the link had rules of its own.
- A UDP packet longer than a link reads no longer ends the link on Windows, where the system fails such a read.
