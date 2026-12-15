use reviu_core::domain::settings::{DiffLayout, Settings, ThemeChoice};

#[test]
fn settings_default_to_system_unified() {
    let settings = Settings::default();
    assert_eq!(settings.theme, ThemeChoice::System);
    assert_eq!(settings.layout, DiffLayout::Unified);
}

#[test]
fn settings_serialize_in_snake_case_and_default_missing_fields() {
    let settings = Settings::default();
    assert_eq!(
        serde_json::to_string(&settings).unwrap(),
        r#"{"theme":"system","layout":"unified"}"#
    );

    let only_theme: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
    assert_eq!(only_theme.theme, ThemeChoice::Dark);
    assert_eq!(only_theme.layout, DiffLayout::Unified);

    let only_layout: Settings = serde_json::from_str(r#"{"layout":"split"}"#).unwrap();
    assert_eq!(only_layout.theme, ThemeChoice::System);
    assert_eq!(only_layout.layout, DiffLayout::Split);

    let round_trip: Settings =
        serde_json::from_str(r#"{"theme":"light","layout":"split"}"#).unwrap();
    assert_eq!(round_trip.theme, ThemeChoice::Light);
    assert_eq!(round_trip.layout, DiffLayout::Split);
}

#[test]
fn settings_reject_unknown_fields() {
    assert!(serde_json::from_str::<Settings>(r#"{"theme":"dark","draftz":true}"#).is_err());
}
