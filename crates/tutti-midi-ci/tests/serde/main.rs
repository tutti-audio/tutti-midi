//! The documents apps persist keep their shape: renaming a variant or a field breaks saved
//! files, so the text is pinned. Run with `--features serde`.
#![cfg(feature = "serde")]

mod media_type;
