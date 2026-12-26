use super::*;

fn refused(builder: Builder) -> (&'static str, String) {
    match builder.settings() {
        Err(Error::InvalidInput { setting, rule }) => (setting, rule),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The documented defaults.
#[test]
fn the_defaults_are_as_documented() {
    let builder = Builder::new();
    let settings = builder.settings().unwrap();
    assert!(builder.notify.is_none());
    assert_eq!(settings.event_capacity, 4096);
    assert_eq!(settings.scheduled_capacity, 1024);
    assert_eq!(settings.sysex_capacity, 65_536);
    assert_eq!(settings.list_interval, Duration::from_secs(1));
    assert_eq!(settings.start_timeout, Duration::from_secs(30));
    assert_eq!(settings.publish_timeout, Duration::from_secs(2));
    assert_eq!(settings.close_timeout, Duration::from_secs(5));
    assert!(settings.sysex);
    assert!(!settings.name.is_empty());
    assert!(MAX_NAME_BYTES.is_none_or(|max| settings.name.len() <= max));
}

/// `Default` is `new`.
#[test]
fn default_is_new() {
    let settings = Builder::default().settings().unwrap();
    assert_eq!(settings.event_capacity, 4096);
}

/// A zero capacity is refused, naming it.
#[test]
fn a_zero_capacity_is_refused_by_name() {
    assert_eq!(
        refused(Builder::new().event_capacity(0)),
        ("event_capacity", "at least 1".to_owned())
    );
    assert_eq!(
        refused(Builder::new().scheduled_capacity(0)).0,
        "scheduled_capacity"
    );
    assert_eq!(
        refused(Builder::new().sysex_capacity(0)).0,
        "sysex_capacity"
    );
    assert!(Builder::new().event_capacity(1).settings().is_ok());
}

/// A capacity past its bound is refused, naming it and the bound; one at the bound is taken.
#[test]
fn a_capacity_past_its_bound_is_refused_by_name() {
    let (setting, reason) = refused(Builder::new().event_capacity(usize::MAX));
    assert_eq!(setting, "event_capacity");
    assert_eq!(reason, format!("at most {}", Builder::MAX_EVENT_CAPACITY));
    let (setting, reason) = refused(Builder::new().scheduled_capacity(usize::MAX));
    assert_eq!(setting, "scheduled_capacity");
    assert_eq!(
        reason,
        format!("at most {}", Builder::MAX_SCHEDULED_CAPACITY)
    );
    let (setting, reason) = refused(Builder::new().sysex_capacity(usize::MAX));
    assert_eq!(setting, "sysex_capacity");
    assert_eq!(reason, format!("at most {}", Builder::MAX_SYSEX_CAPACITY));
    assert_eq!(
        refused(Builder::new().event_capacity(Builder::MAX_EVENT_CAPACITY + 1)).0,
        "event_capacity",
        "one past the bound"
    );
    // `open` refuses before it makes a queue.
    assert!(matches!(
        Builder::new().sysex_capacity(usize::MAX).open(),
        Err(Error::InvalidInput {
            setting: "sysex_capacity",
            ..
        })
    ));
    assert!(
        Builder::new()
            .event_capacity(Builder::MAX_EVENT_CAPACITY)
            .scheduled_capacity(Builder::MAX_SCHEDULED_CAPACITY)
            .sysex_capacity(Builder::MAX_SYSEX_CAPACITY)
            .settings()
            .is_ok()
    );
}

/// A zero interval or timeout is refused, naming it.
#[test]
fn a_zero_duration_is_refused_by_name() {
    assert_eq!(
        refused(Builder::new().list_interval(Duration::ZERO)),
        ("list_interval", "non-zero".to_owned())
    );
    assert_eq!(
        refused(Builder::new().start_timeout(Duration::ZERO)).0,
        "start_timeout"
    );
    assert_eq!(
        refused(Builder::new().publish_timeout(Duration::ZERO)).0,
        "publish_timeout"
    );
    assert!(
        Builder::new()
            .list_interval(Duration::from_nanos(1))
            .settings()
            .is_ok()
    );
}

/// An empty name and a name with a NUL are refused everywhere.
#[test]
fn an_empty_name_and_a_nul_are_refused() {
    assert_eq!(
        refused(Builder::new().name("")),
        ("name", "at least one byte".to_owned())
    );
    assert_eq!(
        refused(Builder::new().name("a\0b")),
        ("name", "no NUL".to_owned())
    );
}

/// With the ALSA backend a name of more than 63 bytes is refused (alsa-lib's limit), counted in
/// bytes.
#[cfg(all(target_os = "linux", alsa_backend))]
#[test]
fn a_long_name_is_refused_with_the_alsa_backend() {
    assert!(Builder::new().name(&"a".repeat(63)).settings().is_ok());
    assert_eq!(
        refused(Builder::new().name(&"a".repeat(64))),
        ("name", "at most 63 bytes".to_owned())
    );
    // 32 two-byte characters are 64 bytes.
    assert_eq!(refused(Builder::new().name(&"é".repeat(32))).0, "name");
}

/// A name that is kept is the name given.
#[test]
fn a_name_is_kept() {
    assert_eq!(
        Builder::new().name("my synth").settings().unwrap().name,
        "my synth"
    );
}

/// Every setting given is the setting kept.
#[test]
fn the_settings_given_are_the_settings_kept() {
    let builder = Builder::new()
        .event_capacity(7)
        .scheduled_capacity(8)
        .sysex_capacity(9)
        .list_interval(Duration::from_millis(10))
        .start_timeout(Duration::from_millis(11))
        .publish_timeout(Duration::from_millis(12))
        .close_timeout(Duration::from_millis(13))
        .sysex(false)
        .notify(|| {});
    let settings = builder.settings().unwrap();
    assert_eq!(
        (
            settings.event_capacity,
            settings.scheduled_capacity,
            settings.sysex_capacity
        ),
        (7, 8, 9)
    );
    assert_eq!(settings.list_interval, Duration::from_millis(10));
    assert_eq!(settings.start_timeout, Duration::from_millis(11));
    assert_eq!(settings.publish_timeout, Duration::from_millis(12));
    assert_eq!(settings.close_timeout, Duration::from_millis(13));
    assert!(!settings.sysex);
    assert!(builder.notify.is_some());
}

/// `open` refuses a bad setting before it touches the operating system, on every target.
#[test]
fn open_refuses_a_bad_setting_first() {
    assert!(matches!(
        Builder::new().event_capacity(0).open(),
        Err(Error::InvalidInput {
            setting: "event_capacity",
            ..
        })
    ));
}
