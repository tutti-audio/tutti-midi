//! The Web MIDI backend in headless Chrome, with the access granted.
//!
//! Run by `wasm-bindgen-test-runner` with a WebDriver: `CHROMEDRIVER` names a chromedriver of the
//! installed Chrome's version, and `webdriver.json` (beside `Cargo.toml`) starts Chrome headless
//! with its content settings allowing `midi` and `midi_sysex`, so `requestMIDIAccess` is granted
//! without a prompt:
//!
//! ```text
//! CHROMEDRIVER=/path/to/chromedriver CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
//!     cargo test -p tutti-midi-os --target wasm32-unknown-unknown --test web_browser
//! ```
//!
//! These cases take the granted path for real: the listing with its connected filter, `Ready`,
//! `open_input`, `open_output`, `send`, `send_at`, the removal of a listener and the closing of a
//! port. The device is the one the system gives Chrome: on Linux ALSA's `Midi Through` pair (its
//! output comes back at its input), which needs `snd-seq` loaded. A case that needs it fails by
//! name where it is missing. Nothing here plugs or unplugs a device, so the relist on `statechange`
//! has not run.
//!
//! Checked in headless Chrome 154, against the `Midi Through` pair: the granted access and `Ready`,
//! the listing and its facts, the capabilities, `open_input` and `open_output`, `send` and
//! `send_at` (the order of the times), System Exclusive with and without the access's `sysex`, the
//! removal of a listener and the closing of a port, observed through the calls the crate makes to
//! the browser and the `connection` the ports end in (including the opens and closes that overlap).
//! The refusal and missing-API paths of `open` run under node (`tests/web`, in CI). Not checked:
//! the relist on `statechange`, a refusal by the user in a real browser (a stand-in rejects under
//! node), an output whose port goes away, Firefox and Safari, and `Client::publish` (a
//! `MainThreadMarker` cannot be made on `wasm32-unknown-unknown`). These cases are not in CI: they
//! need a chromedriver and ALSA's `snd-seq`.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use wasm_bindgen_test::wasm_bindgen_test_configure;

wasm_bindgen_test_configure!(run_in_browser);

mod close;
mod list;
mod support;
mod traffic;
