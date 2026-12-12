//! Derive macros for the MIDI crates' wire and text types.
//!
//! A proc-macro crate holds only what a `macro_rules!` cannot say: a generator written
//! over a user's enum or struct. It depends on no other crate and the code it writes
//! names `::core` and the user's own types only; `CheckedText` also names `::std`'s
//! `String`.
#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use syn::{Data, DeriveInput, Fields, spanned::Spanned};

/// The variants of a fieldless, non-generic, non-empty enum, in declaration order; else an
/// error naming the type, `derive` and what `noun` the derive writes for it.
fn fieldless_variants<'a>(
    input: &'a DeriveInput,
    derive: &str,
    noun: &str,
) -> syn::Result<Vec<&'a syn::Variant>> {
    let ty = &input.ident;
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new(
            ty.span(),
            format!("`{ty}` cannot derive {derive}: only a fieldless enum has a {noun}"),
        ));
    };
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new(
            input.generics.span(),
            format!("`{ty}` cannot derive {derive}: a generic enum has no one {noun} encoding"),
        ));
    }
    if data.variants.is_empty() {
        return Err(syn::Error::new(
            ty.span(),
            format!("`{ty}` cannot derive {derive}: an enum with no variant has no {noun}"),
        ));
    }
    if let Some(variant) = data
        .variants
        .iter()
        .find(|v| !matches!(v.fields, Fields::Unit))
    {
        let name = &variant.ident;
        return Err(syn::Error::new(
            variant.span(),
            format!("`{ty}` cannot derive {derive}: variant `{name}` has fields"),
        ));
    }
    Ok(data.variants.iter().collect())
}

/// Writes `from_wire` and `wire` for a fieldless enum whose variants each stand for one byte.
///
/// The byte is a variant attribute, `#[wire(0x01)]`, an integer literal that fits a `u8`.
/// `const fn from_wire(u8) -> Option<Self>` is `None` for a byte no variant has, and
/// `const fn wire(self) -> u8` is the variant's byte. The enum writes its own `derive`
/// list (`Clone, Copy, Debug, PartialEq, Eq, Hash`).
///
/// A struct, a union, a generic enum, an empty enum, a variant with fields, a variant
/// without exactly one `#[wire(..)]`, a value that is no byte and a byte two variants share
/// are compile errors that name the type and the reason. [`TextEnum`] writes the values over
/// a string: a derive of its own, since the two write different methods.
#[proc_macro_derive(WireEnum, attributes(wire))]
pub fn derive_wire_enum(input: TokenStream) -> TokenStream {
    valued_enum::expand_wire(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Writes `as_str`, `new` and `TryFrom<&str>` for a fieldless enum whose variants each stand
/// for one text.
///
/// The text is a variant attribute, `#[text("cc")]`, a string literal, and
/// `#[text_enum(error = UnlistedText)]` on the enum names the error struct, which has one
/// field `allowed: &'static [&'static str]`: every text in declaration order. `const fn
/// as_str(self) -> &'static str` is the variant's text, `new(&str) -> Option<Self>` and
/// `TryFrom<&str>` read a text back. The enum writes its own `derive` list (`Clone, Copy,
/// Debug, PartialEq, Eq, Hash`). See [`WireEnum`] for why this is a derive of its own.
///
/// A struct, a union, a generic enum, an empty enum, a variant with fields, a variant
/// without exactly one `#[text(..)]`, a value that is no string, a missing `error` and a
/// text two variants share are compile errors that name the type and the reason.
#[proc_macro_derive(TextEnum, attributes(text, text_enum))]
pub fn derive_text_enum(input: TokenStream) -> TokenStream {
    valued_enum::expand_text(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Writes a checked text type's `new`, `as_str`, `TryFrom<&str>`, `TryFrom<String>`,
/// `From<Self> for String` and `Display`.
///
/// It is written on a tuple struct `Name(Store)` with one private field and no generics.
/// The type writes its own `derive` list (`Clone, Debug, PartialEq, Eq, Hash`) and, where it
/// is stored, `cfg_attr(feature = "serde", derive(Serialize, Deserialize), serde(try_from =
/// "String", into = "String"))`: a derive cannot add derives.
/// `#[checked_text(error = Err, held = Held, check = ..)]` names the error type (it
/// implements `From` of what the store refuses), the trait whose `fn hold(&str) ->
/// Result<Store, StoreError>` makes the store from the text, and the check: a closure or fn
/// path that is a `fn(&str) -> Result<(), Err>`. The check runs first, so a character the
/// type does not allow is named before a length, then `hold` makes the store and refuses a
/// length.
///
/// An enum, a union, a named-field, unit or multi-field struct, a generic type and a missing,
/// repeated or incomplete attribute are compile errors that name the type and the reason.
/// The code it writes names `::core` and `::std`'s `String` and `ToOwned`.
#[proc_macro_derive(CheckedText, attributes(checked_text))]
pub fn derive_checked_text(input: TokenStream) -> TokenStream {
    checked_text::expand(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Writes `From<Payload> for Enum` and `TryFrom<Enum> for Payload` for each variant of an
/// enum whose variants are all newtypes.
///
/// The `TryFrom` error is the enum itself, handed back when it holds another variant. The
/// payload types are compared by their tokens, so a type written two ways is not seen as one;
/// a repeat the compiler finds is a conflicting impl.
///
/// A struct, a union, a generic enum, an empty enum, a variant that is not a one-field tuple
/// and two variants with the same payload type are compile errors that name the type and
/// the variants.
#[proc_macro_derive(Payloads)]
pub fn derive_payloads(input: TokenStream) -> TokenStream {
    payloads::expand(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

mod checked_text;
mod payloads;
mod valued_enum;

#[cfg(test)]
mod tests;
