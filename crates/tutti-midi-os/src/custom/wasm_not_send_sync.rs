//! [`WasmNotSendSync`]: what a type must be for the threads a target has.

/// `Send` and `Sync` on every target except `wasm32-unknown-unknown`, where it asks for neither.
///
/// A browser's MIDI objects (`web_sys`) cannot cross threads, so a backend for the web has handles
/// that are neither. This trait is how [`CommonTraits`](crate::custom::CommonTraits) asks for `Send` and `Sync` where threads
/// exist, and for nothing where they do not; on the web, [`Client`](crate::Client),
/// [`Input`](crate::Input), [`Output`](crate::Output) and the halves of a
/// [`VirtualEndpoint`](crate::VirtualEndpoint) are therefore neither `Send` nor `Sync`, and
/// [`Context::spawn`](crate::custom::Context::spawn) is [`Error::Unsupported`](crate::Error::Unsupported). Everywhere else they
/// are both, as their documentation says. The [`VirtualEndpoint`](crate::VirtualEndpoint) itself is
/// neither on any target. The hook of [`Builder::notify`](crate::Builder::notify) is `Send` and `Sync`
/// where it is, and needs only `'static` where it is not.
///
/// Every type has it where it asks for nothing, and every `Send + Sync` type has it elsewhere.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub trait WasmNotSendSync: Send + Sync {}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl<T: Send + Sync> WasmNotSendSync for T {}

/// `Send` and `Sync` on every target except `wasm32-unknown-unknown`, where it asks for neither.
///
/// See the other definition of this trait, which is the one native targets build.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub trait WasmNotSendSync {}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
impl<T> WasmNotSendSync for T {}
