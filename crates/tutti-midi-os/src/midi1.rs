//! MIDI 1.0 bytes into UMP, for the byte-stream backends (WinMM, Web MIDI): `tutti-ump`'s reader on
//! the Group this crate gives a byte stream. The way back is its `byte_stream::Writer`.

#[cfg(winmm_backend)]
pub(crate) use bytes::GROUP;
#[cfg(any(winmm_backend, web_backend, test))]
pub(crate) use bytes::Reader;

#[cfg(any(winmm_backend, web_backend, test))]
mod bytes;

#[cfg(any(winmm_backend, web_backend, test))]
pub(crate) use sent::not_sent;

#[cfg(any(winmm_backend, web_backend, test))]
mod sent;

#[cfg(test)]
mod tests;
