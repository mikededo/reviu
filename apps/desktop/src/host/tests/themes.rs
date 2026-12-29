use reviu_core::app::state::{AppState, Msg, ThemeMsg, ThemeSource};
use reviu_core::domain::theme::{Appearance, ThemeId};
use zgx_script::Value;

use super::super::parse_dispatch;

fn parse(kind: &str, value: Option<Value>) -> Option<Msg> {
    let state = AppState::new();
    let record = match value {
        Some(value) => Value::record([("kind", Value::from(kind)), ("value", value)]),
        None => Value::record([("kind", Value::from(kind))]),
    };
    parse_dispatch(&record, &state)
}

fn theme(message: ThemeMsg) -> Option<Msg> {
    Some(Msg::Theme(message))
}

#[test]
fn theme_dispatch_parses_every_kind_and_rejects_invalid_payloads() {
    assert_eq!(
        parse(
            "theme_create",
            Some(Value::record([
                ("source", Value::from("base")),
                ("base", Value::from("dark")),
            ]))
        ),
        theme(ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)))
    );
    assert_eq!(
        parse(
            "theme_create",
            Some(Value::record([
                ("source", Value::from("base")),
                ("base", Value::from("light")),
            ]))
        ),
        theme(ThemeMsg::Create(ThemeSource::Base(Appearance::Light)))
    );
    assert_eq!(
        parse(
            "theme_create",
            Some(Value::record([
                ("source", Value::from("included")),
                ("id", Value::from("tokyo-night")),
            ]))
        ),
        theme(ThemeMsg::Create(ThemeSource::Included(ThemeId::new(
            "tokyo-night"
        ))))
    );
    assert_eq!(
        parse(
            "theme_create",
            Some(Value::record([
                ("source", Value::from("custom")),
                ("id", Value::from("theme-3")),
            ]))
        ),
        theme(ThemeMsg::Create(ThemeSource::Custom(ThemeId::new(
            "theme-3"
        ))))
    );
    assert_eq!(
        parse("theme_edit", Some(Value::from("theme-1"))),
        theme(ThemeMsg::Edit(ThemeId::new("theme-1")))
    );
    assert_eq!(
        parse("theme_rename", Some(Value::from("Nuevo tema"))),
        theme(ThemeMsg::Rename("Nuevo tema".to_string()))
    );
    assert_eq!(
        parse("theme_rename", Some(Value::from(""))),
        theme(ThemeMsg::Rename(String::new()))
    );
    assert_eq!(
        parse(
            "theme_set_token",
            Some(Value::record([
                ("token", Value::from("reviu.accent")),
                ("value", Value::from("#ff0000")),
            ]))
        ),
        theme(ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "#ff0000".to_string(),
        })
    );
    assert_eq!(
        parse("theme_reset_token", Some(Value::from("reviu.accent"))),
        theme(ThemeMsg::ResetToken("reviu.accent".to_string()))
    );
    assert_eq!(
        parse("theme_filter", Some(Value::from("acento"))),
        theme(ThemeMsg::Filter("acento".to_string()))
    );
    assert_eq!(parse("theme_save", None), theme(ThemeMsg::Save));
    assert_eq!(parse("theme_discard", None), theme(ThemeMsg::Discard));
    assert_eq!(
        parse("theme_delete", Some(Value::from("theme-2"))),
        theme(ThemeMsg::Delete(ThemeId::new("theme-2")))
    );
    assert_eq!(
        parse(
            "theme_assign",
            Some(Value::record([
                ("base", Value::from("dark")),
                ("id", Value::from("theme-2")),
            ]))
        ),
        theme(ThemeMsg::Assign {
            appearance: Appearance::Dark,
            theme: Some(ThemeId::new("theme-2")),
        })
    );
    assert_eq!(
        parse(
            "theme_assign",
            Some(Value::record([
                ("base", Value::from("light")),
                ("id", Value::Nil),
            ]))
        ),
        theme(ThemeMsg::Assign {
            appearance: Appearance::Light,
            theme: None,
        })
    );
    assert_eq!(
        parse(
            "theme_assign",
            Some(Value::record([("base", Value::from("dark"))]))
        ),
        theme(ThemeMsg::Assign {
            appearance: Appearance::Dark,
            theme: None,
        })
    );
    assert_eq!(
        parse("theme_use_default", None),
        theme(ThemeMsg::UseDefault)
    );

    for (kind, value) in [
        (
            "theme_create",
            Some(Value::record([("source", Value::from("other"))])),
        ),
        (
            "theme_create",
            Some(Value::record([("source", Value::from("base"))])),
        ),
        (
            "theme_create",
            Some(Value::record([
                ("source", Value::from("base")),
                ("base", Value::from("system")),
            ])),
        ),
        (
            "theme_create",
            Some(Value::record([("source", Value::from("included"))])),
        ),
        (
            "theme_create",
            Some(Value::record([
                ("source", Value::from("included")),
                ("id", Value::from("   ")),
            ])),
        ),
        (
            "theme_create",
            Some(Value::record([("source", Value::from("custom"))])),
        ),
        (
            "theme_create",
            Some(Value::record([
                ("source", Value::from("custom")),
                ("id", Value::from("   ")),
            ])),
        ),
        ("theme_create", None),
        ("theme_edit", None),
        ("theme_edit", Some(Value::from(""))),
        ("theme_edit", Some(Value::from(1.0))),
        ("theme_rename", None),
        ("theme_rename", Some(Value::from(1.0))),
        (
            "theme_set_token",
            Some(Value::record([("token", Value::from("reviu.accent"))])),
        ),
        (
            "theme_set_token",
            Some(Value::record([
                ("token", Value::from("reviu.accent")),
                ("value", Value::from(1.0)),
            ])),
        ),
        ("theme_reset_token", None),
        ("theme_filter", None),
        ("theme_delete", None),
        ("theme_delete", Some(Value::from(""))),
        (
            "theme_assign",
            Some(Value::record([("base", Value::from("other"))])),
        ),
        (
            "theme_assign",
            Some(Value::record([
                ("base", Value::from("dark")),
                ("id", Value::from(1.0)),
            ])),
        ),
        ("theme_unknown", None),
    ] {
        assert_eq!(parse(kind, value), None, "{kind}");
    }
}
