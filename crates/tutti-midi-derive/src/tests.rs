use quote::quote;

use crate::{checked_text, payloads, valued_enum};

fn wire_out(input: proc_macro2::TokenStream) -> String {
    valued_enum::expand_wire(input)
        .expect("expands")
        .to_string()
}

fn wire_refusal(input: proc_macro2::TokenStream) -> String {
    valued_enum::expand_wire(input)
        .expect_err("the input is refused")
        .to_string()
}

fn text_out(input: proc_macro2::TokenStream) -> String {
    valued_enum::expand_text(input)
        .expect("expands")
        .to_string()
}

fn text_refusal(input: proc_macro2::TokenStream) -> String {
    valued_enum::expand_text(input)
        .expect_err("the input is refused")
        .to_string()
}

/// A wire enum writes `from_wire` and `wire` over each variant's byte, as written.
#[test]
fn a_wire_enum_writes_from_wire_and_wire_over_each_byte() {
    let out = wire_out(quote! {
        enum Sign { #[wire(0)] Positive, #[wire(0x7F)] Negative }
    });
    assert!(out.contains("const fn from_wire (byte : u8)"), "{out}");
    assert!(out.contains("const fn wire (self) -> u8"), "{out}");
    assert!(
        out.contains("0 => :: core :: option :: Option :: Some (Self :: Positive)")
            && out.contains("0x7F => :: core :: option :: Option :: Some (Self :: Negative)"),
        "{out}"
    );
    assert!(!out.contains(":: std"), "{out}");
}

/// Two variants with one byte could not both be read back.
#[test]
fn a_wire_enum_refuses_a_byte_two_variants_share() {
    let msg = wire_refusal(quote! {
        enum Sign { #[wire(1)] A, #[wire(0x01)] B }
    });
    assert!(
        msg.contains("`Sign`") && msg.contains("`A` and `B`") && msg.contains("value 1"),
        "{msg}"
    );
}

/// The byte is an integer literal that fits a `u8`, on every variant, once.
#[test]
fn a_wire_enum_refuses_a_variant_without_a_byte() {
    for (input, reason) in [
        (
            quote! { enum E { A } },
            "variant `A` needs exactly one `#[wire(..)]`",
        ),
        (
            quote! { enum E { #[wire(1)] #[wire(2)] A } },
            "variant `A` needs exactly one `#[wire(..)]`",
        ),
        (
            quote! { enum E { #[wire(256)] A } },
            "variant `A` has a value that is no byte",
        ),
        (
            quote! { enum E { #[wire("a")] A } },
            "variant `A` has a value that is no byte",
        ),
        (
            quote! { enum E { #[wire(-1)] A } },
            "variant `A` has a value that is no byte",
        ),
    ] {
        let msg = wire_refusal(input);
        assert!(msg.contains("`E`") && msg.contains(reason), "{msg}");
    }
}

/// What is no fieldless enum has no variants to number.
#[test]
fn a_wire_or_text_enum_refuses_what_is_not_a_fieldless_enum() {
    for refuse in [wire_refusal as fn(_) -> String, text_refusal] {
        for (input, reason) in [
            (quote! { struct E { a: u8 } }, "only a fieldless enum"),
            (quote! { union E { a: u8, b: i8 } }, "only a fieldless enum"),
            (quote! { enum E<T> { A } }, "a generic enum"),
            (quote! { enum E {} }, "an enum with no variant"),
            (quote! { enum E { A(u8) } }, "variant `A` has fields"),
        ] {
            let msg = refuse(input);
            assert!(msg.contains("`E`") && msg.contains(reason), "{msg}");
        }
    }
}

/// A text enum writes `as_str`, `new` and `TryFrom<&str>` whose error lists every text.
#[test]
fn a_text_enum_writes_its_methods_and_lists_the_texts_in_declaration_order() {
    let out = text_out(quote! {
        #[text_enum(error = UnlistedText)]
        enum Kind { #[text("cc")] ControlChange, #[text("chPress")] ChannelPressure }
    });
    assert!(
        out.contains("const fn as_str (self) -> & 'static str"),
        "{out}"
    );
    assert!(out.contains("fn new (text : & str)"), "{out}");
    assert!(out.contains("type Error = UnlistedText"), "{out}");
    assert!(
        out.contains("UnlistedText { allowed : & [\"cc\" , \"chPress\"] }"),
        "{out}"
    );
    assert!(!out.contains(":: std"), "{out}");
}

/// Two variants with one text could not both be read back.
#[test]
fn a_text_enum_refuses_a_text_two_variants_share() {
    let msg = text_refusal(quote! {
        #[text_enum(error = UnlistedText)]
        enum Kind { #[text("cc")] A, #[text("cc")] B }
    });
    assert!(
        msg.contains("`Kind`") && msg.contains("`A` and `B`") && msg.contains("\"cc\""),
        "{msg}"
    );
}

/// The text is a string literal on every variant, once, and the error struct is named.
#[test]
fn a_text_enum_refuses_a_missing_or_wrong_value_or_error() {
    for (input, reason) in [
        (
            quote! { #[text_enum(error = E)] enum Kind { A } },
            "variant `A` needs exactly one `#[text(..)]`",
        ),
        (
            quote! { #[text_enum(error = E)] enum Kind { #[text(1)] A } },
            "variant `A` has a value that is no string",
        ),
        (
            quote! { enum Kind { #[text("a")] A } },
            "it needs exactly one `#[text_enum(error = Name)]`",
        ),
        (
            quote! { #[text_enum] enum Kind { #[text("a")] A } },
            "expected attribute arguments",
        ),
    ] {
        let msg = text_refusal(input);
        assert!(msg.contains("`Kind`") && msg.contains(reason), "{msg}");
    }
}

fn checked_out(input: proc_macro2::TokenStream) -> String {
    checked_text::expand(input).expect("expands").to_string()
}

fn checked_refusal(input: proc_macro2::TokenStream) -> String {
    checked_text::expand(input)
        .expect_err("the input is refused")
        .to_string()
}

/// The check is called before the store holds the text, so a character is named before a length.
#[test]
fn a_checked_text_runs_its_check_before_the_store_holds_the_text() {
    let out = checked_out(quote! {
        #[checked_text(error = PeTextError, held = Held, check = |t| alphabet(t, |b| b.is_ascii(), "ASCII"))]
        struct Name(Text<1, 8>);
    });
    let check = out.find("check (text) ?").expect("calls the check");
    let hold = out
        .find("as Held > :: hold (text)")
        .expect("holds the text");
    assert!(check < hold, "{out}");
    assert!(
        out.contains("| t | alphabet (t , | b | b . is_ascii () , \"ASCII\")"),
        "{out}"
    );
    for written in [
        "pub fn new (text : & str)",
        "pub fn as_str (& self)",
        "TryFrom < & str > for Name",
        "TryFrom < :: std :: string :: String > for Name",
        "From < Name > for :: std :: string :: String",
        "Display for Name",
    ] {
        assert!(out.contains(written), "{written}: {out}");
    }
}

/// A fn path is a check as a closure is.
#[test]
fn a_checked_text_check_may_be_a_fn_path() {
    let out = checked_out(quote! {
        #[checked_text(held = Held, error = E, check = checks::name)]
        struct Name(String);
    });
    assert!(out.contains("= checks :: name ;"), "{out}");
}

/// Without a tuple struct of one field and the whole attribute there is no text to check.
#[test]
fn a_checked_text_refuses_what_it_cannot_write_naming_the_type() {
    let attr = quote! { #[checked_text(error = E, held = H, check = f)] };
    for (input, reason) in [
        (
            quote! { #attr enum Name { A } },
            "only a struct holds checked text",
        ),
        (
            quote! { #attr struct Name { text: String } },
            "a tuple struct with one field",
        ),
        (
            quote! { #attr struct Name(String, u8); },
            "a tuple struct with one field",
        ),
        (
            quote! { #attr struct Name; },
            "a tuple struct with one field",
        ),
        (quote! { #attr struct Name<T>(T); }, "a generic type"),
        (
            quote! { #attr struct Name(pub String); },
            "its field is private",
        ),
        (
            quote! { struct Name(String); },
            "it needs exactly one `#[checked_text(",
        ),
        (
            quote! { #[checked_text(error = E, held = H)] struct Name(String); },
            "it needs exactly one `#[checked_text(",
        ),
        (
            quote! { #[checked_text(held = H, check = f)] struct Name(String); },
            "it needs exactly one `#[checked_text(",
        ),
        (
            quote! { #[checked_text(error = E, error = F, held = H, check = f)] struct Name(String); },
            "each `checked_text` key is given once",
        ),
        (
            quote! { #[checked_text(error = E, held = H, check = )] struct Name(String); },
            "expected a closure or a fn path",
        ),
    ] {
        let msg = checked_refusal(input);
        assert!(
            msg.contains("Name") && msg.contains(reason),
            "{reason}: {msg}"
        );
    }
}

fn payloads_out(input: proc_macro2::TokenStream) -> String {
    payloads::expand(input).expect("expands").to_string()
}

fn payloads_refusal(input: proc_macro2::TokenStream) -> String {
    payloads::expand(input)
        .expect_err("the input is refused")
        .to_string()
}

/// Each newtype variant gets a `From` of its payload and a `TryFrom` that hands the enum back.
#[test]
fn a_payloads_enum_converts_each_variant_both_ways() {
    let out = payloads_out(quote! {
        enum Data { Name(Text), List(List<Entry>) }
    });
    for written in [
        "From < Text > for Data",
        "TryFrom < Data > for Text",
        "From < List < Entry > > for Data",
        "TryFrom < Data > for List < Entry >",
        "type Error = Data",
        "other => :: core :: result :: Result :: Err (other)",
    ] {
        assert!(out.contains(written), "{written}: {out}");
    }
}

/// Two variants of one payload type would make `From` ambiguous.
#[test]
fn a_payloads_enum_refuses_a_payload_type_two_variants_hold() {
    let msg = payloads_refusal(quote! { enum Data { A(List<u8>), B(List < u8 >) } });
    assert!(
        msg.contains("`Data`") && msg.contains("`A` and `B`") && msg.contains("List"),
        "{msg}"
    );
}

/// Only an enum of one-field tuple variants converts.
#[test]
fn a_payloads_enum_refuses_what_is_not_a_newtype_enum() {
    for (input, reason) in [
        (quote! { struct Data(u8); }, "only an enum"),
        (quote! { enum Data<T> { A(T) } }, "a generic enum"),
        (quote! { enum Data {} }, "an enum with no variant"),
        (quote! { enum Data { A } }, "variant `A` is not a newtype"),
        (
            quote! { enum Data { A(u8, u8) } },
            "variant `A` is not a newtype",
        ),
        (
            quote! { enum Data { A { x: u8 } } },
            "variant `A` is not a newtype",
        ),
    ] {
        let msg = payloads_refusal(input);
        assert!(
            msg.contains("`Data`") && msg.contains(reason),
            "{reason}: {msg}"
        );
    }
}
