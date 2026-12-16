use super::*;

/// A name that does not say who made the port takes the maker before it.
#[test]
fn a_name_without_its_maker_gets_it_first() {
    assert_eq!(
        display_name(Some("Keystep"), Some("Arturia"), "id-1"),
        "Arturia Keystep"
    );
}

/// A name that holds the maker is shown as it is.
#[test]
fn a_name_that_holds_its_maker_is_unchanged() {
    assert_eq!(
        display_name(Some("Arturia Keystep"), Some("Arturia"), "id-1"),
        "Arturia Keystep"
    );
}

/// With no maker, or a blank one, the name is its own.
#[test]
fn no_maker_leaves_the_name() {
    assert_eq!(display_name(Some("Keystep"), None, "id-1"), "Keystep");
    assert_eq!(display_name(Some("Keystep"), Some("  "), "id-1"), "Keystep");
}

/// A port with no name is shown by its id, as the one thing the browser always gives.
#[test]
fn no_name_is_shown_by_the_id() {
    assert_eq!(display_name(None, None, "id-1"), "id-1");
    assert_eq!(display_name(Some(" "), None, "id-1"), "id-1");
    assert_eq!(display_name(None, Some("Arturia"), "id-1"), "Arturia id-1");
}
