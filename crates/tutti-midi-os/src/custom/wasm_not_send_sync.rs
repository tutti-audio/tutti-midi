//! [`WasmNotSendSync`]: a bound that is `Send + Sync` except on the web.

/// A bound that means `Send + Sync` everywhere except on `wasm32-unknown-unknown`, where it means
/// nothing.
///
/// A browser's MIDI objects (`web_sys`) cannot cross threads, so a backend for the web has
/// objects that are neither `Send` nor `Sync`. [`CommonTraits`](crate::custom::CommonTraits) uses
/// this trait to ask for `Send` and `Sync` where threads exist, and for nothing where they do not.
/// On the web [`Client`](crate::Client), [`Input`](crate::Input), [`Output`](crate::Output) and the
/// halves of a [`VirtualEndpoint`](crate::VirtualEndpoint) are therefore neither, and
/// [`Context::spawn`](crate::custom::Context::spawn) returns
/// [`Error::Unsupported`](crate::Error::Unsupported). The function set with
/// [`Builder::notify`](crate::Builder::notify) follows the same rule.
///
/// Every `Send + Sync` type implements it, and on the web every type does.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub trait WasmNotSendSync: Send + Sync {}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl<T: Send + Sync> WasmNotSendSync for T {}

/// A bound that means `Send + Sync` everywhere except on `wasm32-unknown-unknown`, where it means
/// nothing.
///
/// This is the definition the web builds: it asks for nothing, and every type implements it.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub trait WasmNotSendSync {}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
impl<T> WasmNotSendSync for T {}
