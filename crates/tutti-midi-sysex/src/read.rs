//! The field readers every Universal System Exclusive grammar is built from, over a message's
//! payload bytes: a 7-bit data byte and a 14-bit value sent least significant byte first
//! (M1 p.40, p.57), as [`winnow`] parsers.

use winnow::Parser;
use winnow::error::ContextError;
use winnow::token::any;

use tutti_ump::{U7, U14};

/// The result of a field reader: the value, or a failed read that [`winnow`] backtracks over.
pub type Res<T> = winnow::ModalResult<T, ContextError>;

/// A 7-bit data byte as a [`U7`].
///
/// # Errors
///
/// A failed read, backtracking, when the input is empty or the byte has its top bit set.
pub fn u7(input: &mut &[u8]) -> Res<U7> {
    any.verify_map(U7::new).parse_next(input)
}

/// A 14-bit value sent least significant byte first (M1 p.40, p.57).
///
/// # Errors
///
/// A failed read, backtracking, when either byte is missing or has its top bit set.
pub fn u14(input: &mut &[u8]) -> Res<U14> {
    (u7, u7)
        .map(|(lsb, msb)| U14::from_halves(msb, lsb))
        .parse_next(input)
}
