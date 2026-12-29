use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use reviu_core::app::state::{
    AppState, Effect, Load, Msg, Settings, ThemeDraft, ThemeMsg, ThemeSource, update,
};
use reviu_core::app::view;
use reviu_core::domain::theme::{
    Appearance, CustomTheme, ThemeId, ThemeNameError, TokenGroup, TokenKind, catalog,
    check_theme_name, included_themes, next_theme_id, offered_included_themes, parse_token,
    token_spec,
};
use reviu_core::domain::workspace::Repo;

fn spec(name: &str) -> &'static reviu_core::domain::theme::TokenSpec {
    token_spec(name).unwrap_or_else(|| panic!("missing token {name}"))
}

fn theme(id: &str, name: &str, base: Appearance, tokens: &[(&str, &str)]) -> CustomTheme {
    CustomTheme {
        id: ThemeId::new(id),
        name: name.to_string(),
        base,
        tokens: tokens
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    }
}

fn state_with(settings: Settings) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(settings)));
    state
}

fn theme_msg(state: &mut AppState, msg: ThemeMsg) -> Vec<Effect> {
    update(state, Msg::Theme(msg))
}

fn draft(state: &AppState) -> &ThemeDraft {
    state.theme_draft.as_ref().expect("draft")
}

#[test]
fn catalog_groups_labels_and_kinds_are_consistent() {
    let mut names = BTreeSet::new();
    let mut labels_by_group: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for token in catalog() {
        assert!(names.insert(token.name), "duplicate token {}", token.name);
        assert!(!token.label.trim().is_empty());
        assert!(
            labels_by_group
                .entry(token.group.id())
                .or_default()
                .insert(token.label),
            "duplicate label {} in {}",
            token.label,
            token.group.id()
        );
        assert!(!token.group.title().is_empty());
    }
    for group in TokenGroup::ALL {
        assert!(
            catalog().iter().any(|token| token.group == group),
            "empty group {}",
            group.id()
        );
    }
    assert!(!names.contains("reviu.size.unifiedGutter"));
    assert!(!names.contains("background"));
    assert!(!names.contains("scrollbar.track"));
    assert!(!names.contains("backdrop"));
}

#[test]
fn included_themes_hold_canonical_colours_under_unique_ids_and_names() {
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::from([
        Appearance::Dark.base_name().to_lowercase(),
        Appearance::Light.base_name().to_lowercase(),
    ]);
    for theme in included_themes() {
        assert!(ids.insert(theme.id.as_str()), "duplicate id {}", theme.id);
        assert!(
            names.insert(theme.name.to_lowercase()),
            "duplicate name {}",
            theme.name
        );
        assert!(
            !theme.id.as_str().starts_with("theme-"),
            "{} reads as a custom theme's id",
            theme.id
        );
        for (name, value) in &theme.tokens {
            let token = spec(name);
            assert_eq!(token.kind, TokenKind::Color, "{name} in {}", theme.id);
            assert_eq!(
                parse_token(token, value).as_deref(),
                Some(value.as_str()),
                "{name} in {}",
                theme.id
            );
        }
    }
    for base in [Appearance::Dark, Appearance::Light] {
        let count = included_themes()
            .iter()
            .filter(|theme| theme.base == base)
            .count();
        assert!(count >= 5, "{count} included {} themes", base.id());
    }
}

#[test]
fn parse_colour_accepts_short_and_long_forms_and_canonicalizes() {
    let token = spec("reviu.accent");
    assert_eq!(parse_token(token, "#ABC").as_deref(), Some("#aabbcc"));
    assert_eq!(parse_token(token, "abc").as_deref(), Some("#aabbcc"));
    assert_eq!(parse_token(token, "#ABCD").as_deref(), Some("#aabbccdd"));
    assert_eq!(parse_token(token, "AbCdEf").as_deref(), Some("#abcdef"));
    assert_eq!(
        parse_token(token, " 11223344 ").as_deref(),
        Some("#11223344")
    );
    for invalid in ["", "#12", "#12345", "#1234567", "gggggg", "#gggggg"] {
        assert_eq!(parse_token(token, invalid), None, "{invalid:?}");
    }
}

#[test]
fn parse_numbers_respects_limits_and_shortest_form() {
    let size = spec("reviu.font.size.12");
    assert_eq!(parse_token(size, "8").as_deref(), Some("8"));
    assert_eq!(parse_token(size, "32.0").as_deref(), Some("32"));
    assert_eq!(parse_token(size, " 13.50 ").as_deref(), Some("13.5"));
    for invalid in ["7.99", "32.01", "NaN", "inf", "-inf", "abc", ""] {
        assert_eq!(parse_token(size, invalid), None, "{invalid:?}");
    }
    let line = spec("reviu.font.line.doc");
    assert_eq!(parse_token(line, "10").as_deref(), Some("10"));
    assert_eq!(parse_token(line, "21.87").as_deref(), Some("21.87"));
    assert_eq!(parse_token(line, "48").as_deref(), Some("48"));
    assert_eq!(parse_token(line, "48.1"), None);
    let weight = spec("font.weight.semibold");
    assert_eq!(parse_token(weight, "100").as_deref(), Some("100"));
    assert_eq!(parse_token(weight, "900").as_deref(), Some("900"));
    assert_eq!(parse_token(weight, "99"), None);
    assert_eq!(parse_token(weight, "901"), None);
    let space = spec("reviu.space.4");
    assert_eq!(parse_token(space, "0").as_deref(), Some("0"));
    assert_eq!(parse_token(space, "-0").as_deref(), Some("0"));
    assert_eq!(parse_token(space, "64").as_deref(), Some("64"));
    assert_eq!(parse_token(space, "64.5"), None);
    for (name, min, max, step) in [
        ("reviu.size.sidebar", 180.0, 480.0, 1.0),
        ("reviu.size.sidebarCompact", 180.0, 480.0, 1.0),
        ("reviu.size.files", 212.0, 560.0, 1.0),
        ("reviu.size.filesCompact", 212.0, 560.0, 1.0),
        ("reviu.size.panel", 320.0, 720.0, 1.0),
        ("reviu.size.gutter", 24.0, 72.0, 1.0),
        ("reviu.size.sign", 8.0, 32.0, 1.0),
        ("reviu.size.row", 20.0, 56.0, 1.0),
        ("reviu.size.sidebarRow", 20.0, 56.0, 1.0),
        ("reviu.size.control", 20.0, 56.0, 1.0),
        ("reviu.size.bar", 20.0, 56.0, 1.0),
        ("reviu.size.contentInset", 0.0, 40.0, 1.0),
        ("radius.sm", 0.0, 32.0, 1.0),
        ("radius.full", 0.0, 999.0, 1.0),
        ("motion.duration.fast", 0.0, 1000.0, 10.0),
    ] {
        let token = spec(name);
        assert_eq!(token.kind, TokenKind::Number { min, max, step }, "{name}");
        let min_text = min.to_string();
        let max_text = max.to_string();
        assert_eq!(
            parse_token(token, &min_text).as_deref(),
            Some(min_text.as_str()),
            "{name} min"
        );
        assert_eq!(
            parse_token(token, &max_text).as_deref(),
            Some(max_text.as_str()),
            "{name} max"
        );
        assert_eq!(
            parse_token(token, &(min - 1.0).to_string()),
            None,
            "{name} below"
        );
        assert_eq!(
            parse_token(token, &(max + 1.0).to_string()),
            None,
            "{name} above"
        );
    }
}

#[test]
fn a_new_id_is_free_even_after_the_last_number() {
    let last = format!("theme-{}", u64::MAX);
    let themes = [
        theme(&last, "Uno", Appearance::Dark, &[]),
        theme("theme-1", "Dos", Appearance::Dark, &[]),
    ];
    assert_eq!(next_theme_id(&themes).as_str(), "theme-2");
}

#[test]
fn parse_font_trims_checks_length_and_rejects_controls() {
    let token = spec("font.sans");
    assert_eq!(
        parse_token(token, "  Inter Variable  ").as_deref(),
        Some("Inter Variable")
    );
    assert_eq!(parse_token(token, "   "), None);
    assert_eq!(parse_token(token, "\u{0007}Mono"), None);
    assert_eq!(parse_token(token, "In\u{0000}ter"), None);
    for reference in ["{}", "{font.mono}", "$font.mono", "alpha()"] {
        assert_eq!(parse_token(token, reference), None, "{reference}");
    }
    let hundred = "a".repeat(100);
    assert_eq!(parse_token(token, &hundred), Some(hundred));
    assert_eq!(parse_token(token, &"a".repeat(101)), None);
}

#[test]
fn parse_shadow_checks_magnitudes_blur_and_colour() {
    let token = spec("reviu.shadow.dialog");
    assert_eq!(
        parse_token(token, "0 24 64 0 #00000080").as_deref(),
        Some("0 24 64 0 #00000080")
    );
    assert_eq!(
        parse_token(token, " 0 24.0 64 0 FFF ").as_deref(),
        Some("0 24 64 0 #ffffff")
    );
    assert_eq!(
        parse_token(token, "-200 0 0 200 #000").as_deref(),
        Some("-200 0 0 200 #000000")
    );
    for invalid in [
        "0 0 -1 0 #000000",
        "201 0 0 0 #000000",
        "0 -201 0 0 #000000",
        "0 0 0 201 #000000",
        "0 0 0 0",
        "0 0 0 0 nope",
        "NaN 0 0 0 #000000",
        "inf 0 0 0 #000000",
    ] {
        assert_eq!(parse_token(token, invalid), None, "{invalid:?}");
    }
}

#[test]
fn parse_choice_canonicalizes_known_easings() {
    let token = spec("motion.ease.standard");
    for easing in [
        "linear",
        "out(2)",
        "out(3)",
        "inOut(2)",
        "inOut(3)",
        "cubicBezier(0.25, 0.1, 0.25, 1)",
    ] {
        assert_eq!(parse_token(token, easing).as_deref(), Some(easing));
    }
    assert_eq!(
        parse_token(token, " cubicBezier(0.25,0.1,0.25,1) ").as_deref(),
        Some("cubicBezier(0.25, 0.1, 0.25, 1)")
    );
    assert_eq!(parse_token(token, "out(4)"), None);
    assert_eq!(parse_token(token, "cubicBezier(0.2, 0.1, 0.25, 1)"), None);
    assert_eq!(parse_token(token, "linear").as_deref(), Some("linear"));
}

#[test]
fn create_copies_source_and_picks_a_free_name_and_next_id() {
    let mut state = state_with(Settings {
        themes: vec![
            theme(
                "theme-2",
                "Mine",
                Appearance::Light,
                &[("reviu.accent", "#123456")],
            ),
            theme("theme-7", "Zeron Dark copia", Appearance::Dark, &[]),
        ],
        ..Settings::default()
    });
    assert!(
        theme_msg(
            &mut state,
            ThemeMsg::Create(ThemeSource::Base(Appearance::Dark))
        )
        .is_empty()
    );
    let draft = state.theme_draft.as_ref().expect("draft");
    assert_eq!(draft.theme.id, ThemeId::new("theme-8"));
    assert_eq!(draft.theme.base, Appearance::Dark);
    assert!(draft.theme.tokens.is_empty());
    assert!(draft.saved.is_none());
    assert_eq!(draft.theme.name, "Zeron Dark copia 2");
    assert!(draft.dirty());
    assert!(draft.filter.is_empty());

    theme_msg(&mut state, ThemeMsg::Discard);
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Custom(ThemeId::new("theme-2"))),
    );
    let draft = state.theme_draft.as_ref().expect("draft");
    assert_eq!(draft.theme.base, Appearance::Light);
    assert_eq!(draft.theme.tokens["reviu.accent"], "#123456");
    assert_eq!(draft.theme.name, "Mine copia");
    assert!(draft.saved.is_none());
    assert_eq!(draft.theme.id, ThemeId::new("theme-8"));

    theme_msg(&mut state, ThemeMsg::Discard);
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Custom(ThemeId::new("missing"))),
    );
    assert!(state.theme_draft.is_none());
}

#[test]
fn edit_opens_theme_and_create_edit_respect_unsaved_draft() {
    let settings = Settings {
        themes: vec![
            theme(
                "theme-1",
                "Uno",
                Appearance::Dark,
                &[("reviu.accent", "#111111")],
            ),
            theme("theme-2", "Dos", Appearance::Light, &[]),
        ],
        ..Settings::default()
    };
    let mut state = state_with(settings);
    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("missing")));
    assert!(state.theme_draft.is_none());

    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-1")));
    let draft = state.theme_draft.as_ref().expect("draft");
    assert_eq!(draft.theme.name, "Uno");
    assert_eq!(draft.theme.tokens["reviu.accent"], "#111111");
    assert_eq!(
        draft.saved.as_ref().map(|saved| saved.id.clone()),
        Some(ThemeId::new("theme-1"))
    );
    assert!(!draft.dirty());

    theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "#222222".to_string(),
        },
    );
    assert!(state.theme_draft.as_ref().expect("draft").dirty());
    let before = state.theme_draft.clone();
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Light)),
    );
    assert_eq!(state.theme_draft, before);
    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-2")));
    assert_eq!(state.theme_draft, before);

    theme_msg(&mut state, ThemeMsg::Discard);
    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-1")));
    assert!(!state.theme_draft.as_ref().expect("draft").dirty());
    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-2")));
    assert_eq!(state.theme_draft.as_ref().expect("draft").theme.name, "Dos");
}

#[test]
fn before_settings_load_only_discard_acts() {
    let mut state = AppState::new();
    let draft = ThemeDraft {
        theme: theme("theme-1", "Borrador", Appearance::Dark, &[]),
        saved: None,
        filter: "x".to_string(),
    };
    state.theme_draft = Some(draft.clone());
    let settings = state.settings.clone();
    for message in [
        ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)),
        ThemeMsg::Edit(ThemeId::new("theme-1")),
        ThemeMsg::Rename("Otro".to_string()),
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "#111111".to_string(),
        },
        ThemeMsg::ResetToken("reviu.accent".to_string()),
        ThemeMsg::Filter("y".to_string()),
        ThemeMsg::Save,
        ThemeMsg::Delete(ThemeId::new("theme-1")),
        ThemeMsg::Assign {
            appearance: Appearance::Dark,
            theme: Some(ThemeId::new("theme-1")),
        },
        ThemeMsg::UseDefault,
    ] {
        let effects = theme_msg(&mut state, message);
        assert!(effects.is_empty());
        assert_eq!(state.theme_draft, Some(draft.clone()));
        assert_eq!(state.settings, settings);
    }
    let effects = theme_msg(&mut state, ThemeMsg::Discard);
    assert!(effects.is_empty());
    assert!(state.theme_draft.is_none());

    let mut failed = AppState::new();
    update(&mut failed, Msg::SettingsLoaded(Err("broken".to_string())));
    failed.theme_draft = Some(draft.clone());
    assert!(theme_msg(&mut failed, ThemeMsg::Rename("Otro".to_string())).is_empty());
    assert_eq!(failed.theme_draft, Some(draft));
    theme_msg(&mut failed, ThemeMsg::Discard);
    assert!(failed.theme_draft.is_none());
}

#[test]
fn set_token_validates_canonicalizes_and_reset_removes_overrides() {
    let mut state = state_with(Settings::default());
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)),
    );
    assert_eq!(draft(&state).theme.tokens.len(), 0);

    let effects = theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.unknown".to_string(),
            value: "#ffffff".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert!(draft(&state).theme.tokens.is_empty());

    let effects = theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "not-a-colour".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert!(draft(&state).theme.tokens.is_empty());

    theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "ABC".to_string(),
        },
    );
    assert_eq!(draft(&state).theme.tokens["reviu.accent"], "#aabbcc");

    theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.window".to_string(),
            value: "#0e0e10".to_string(),
        },
    );
    assert_eq!(draft(&state).theme.tokens["reviu.window"], "#0e0e10");
    let view = view::themes(&state);
    let draft_view = view.draft.as_ref().expect("draft view");
    let window = draft_view
        .groups
        .iter()
        .flat_map(|group| &group.tokens)
        .find(|row| row.name == "reviu.window")
        .expect("window row");
    assert!(window.overridden);
    assert_eq!(draft_view.tokens["reviu.window"], "#0e0e10");

    theme_msg(&mut state, ThemeMsg::ResetToken("reviu.window".to_string()));
    assert!(!draft(&state).theme.tokens.contains_key("reviu.window"));
    theme_msg(&mut state, ThemeMsg::ResetToken("missing".to_string()));
    assert_eq!(draft(&state).theme.tokens.len(), 1);
}

#[test]
fn save_validates_trims_assigns_new_and_preserves_existing_assignments() {
    let settings = Settings {
        themes: vec![
            theme(
                "theme-1",
                "Uno",
                Appearance::Dark,
                &[("reviu.accent", "#111111")],
            ),
            theme("theme-2", "Dos", Appearance::Light, &[]),
        ],
        dark_theme: Some(ThemeId::new("theme-1")),
        light_theme: Some(ThemeId::new("theme-2")),
        ..Settings::default()
    };
    let mut state = state_with(settings.clone());
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Light)),
    );
    let draft = state.theme_draft.clone().expect("draft");

    for invalid in ["   ", "Zeron Dark", "github light", "uno", "DOS"] {
        theme_msg(&mut state, ThemeMsg::Rename(invalid.to_string()));
        let effects = theme_msg(&mut state, ThemeMsg::Save);
        assert!(effects.is_empty(), "invalid name {invalid:?} saved");
        assert!(state.theme_draft.is_some());
        assert_eq!(state.settings, settings);
    }
    theme_msg(&mut state, ThemeMsg::Rename("x".repeat(61)));
    assert!(theme_msg(&mut state, ThemeMsg::Save).is_empty());
    assert_eq!(state.settings, settings);

    theme_msg(&mut state, ThemeMsg::Rename("  Tema nuevo  ".to_string()));
    let effects = theme_msg(&mut state, ThemeMsg::Save);
    let expected = Settings {
        themes: vec![
            settings.themes[0].clone(),
            settings.themes[1].clone(),
            CustomTheme {
                id: draft.theme.id.clone(),
                name: "Tema nuevo".to_string(),
                base: Appearance::Light,
                tokens: draft.theme.tokens.clone(),
            },
        ],
        dark_theme: Some(ThemeId::new("theme-1")),
        light_theme: Some(draft.theme.id.clone()),
        ..Settings::default()
    };
    assert_eq!(effects, vec![Effect::SaveSettings(expected.clone())]);
    assert_eq!(state.settings, expected);
    assert!(state.theme_draft.is_none());

    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-1")));
    theme_msg(
        &mut state,
        ThemeMsg::Rename("  Uno renombrado  ".to_string()),
    );
    theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "#ffffff".to_string(),
        },
    );
    let effects = theme_msg(&mut state, ThemeMsg::Save);
    let updated = &state.settings.themes[0];
    assert_eq!(updated.name, "Uno renombrado");
    assert_eq!(updated.tokens["reviu.accent"], "#ffffff");
    assert_eq!(state.settings.dark_theme, Some(ThemeId::new("theme-1")));
    assert_eq!(state.settings.light_theme, Some(draft.theme.id.clone()));
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);

    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-1")));
    theme_msg(&mut state, ThemeMsg::Rename("tema NUEVO".to_string()));
    assert!(theme_msg(&mut state, ThemeMsg::Save).is_empty());
    theme_msg(&mut state, ThemeMsg::Discard);

    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)),
    );
    theme_msg(&mut state, ThemeMsg::Rename("uno renombrado".to_string()));
    assert!(theme_msg(&mut state, ThemeMsg::Save).is_empty());
}

#[test]
fn delete_returns_assignments_to_the_default_and_use_default_sets_both() {
    let settings = Settings {
        themes: vec![
            theme("theme-1", "Uno", Appearance::Dark, &[]),
            theme("theme-2", "Dos", Appearance::Light, &[]),
        ],
        dark_theme: Some(ThemeId::new("theme-1")),
        light_theme: Some(ThemeId::new("theme-1")),
        ..Settings::default()
    };
    let mut state = state_with(settings);
    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-2")));
    let effects = theme_msg(&mut state, ThemeMsg::Delete(ThemeId::new("theme-1")));
    assert_eq!(
        state.settings.themes,
        vec![theme("theme-2", "Dos", Appearance::Light, &[])]
    );
    assert_eq!(
        state.settings.dark_theme,
        Some(Appearance::Dark.default_theme())
    );
    assert_eq!(
        state.settings.light_theme,
        Some(Appearance::Light.default_theme())
    );
    assert_eq!(state.theme_draft.as_ref().expect("draft").theme.name, "Dos");
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);

    let effects = theme_msg(&mut state, ThemeMsg::Delete(ThemeId::new("theme-2")));
    assert!(state.settings.themes.is_empty());
    assert!(state.theme_draft.is_none());
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);

    let mut state = state_with(Settings {
        themes: vec![theme("theme-1", "Uno", Appearance::Dark, &[])],
        dark_theme: Some(ThemeId::new("theme-1")),
        light_theme: Some(ThemeId::new("theme-1")),
        ..Settings::default()
    });
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)),
    );
    let effects = theme_msg(&mut state, ThemeMsg::UseDefault);
    assert!(state.theme_draft.is_none());
    assert_eq!(
        state.settings.dark_theme,
        Some(Appearance::Dark.default_theme())
    );
    assert_eq!(
        state.settings.light_theme,
        Some(Appearance::Light.default_theme())
    );
    assert_eq!(
        state.settings.themes,
        vec![theme("theme-1", "Uno", Appearance::Dark, &[])]
    );
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);
}

#[test]
fn use_default_lands_on_the_base_theme_when_a_custom_one_holds_the_default_id() {
    let settings = Settings {
        themes: vec![theme(
            "reviu-dark",
            "Ilegible",
            Appearance::Dark,
            &[("reviu.surface", "#ffffff"), ("text", "#ffffff")],
        )],
        dark_theme: Some(ThemeId::new("reviu-dark")),
        ..Settings::default()
    };
    let mut state = state_with(settings);

    theme_msg(&mut state, ThemeMsg::UseDefault);

    assert_eq!(state.settings.dark_theme, None);
    assert_eq!(
        state.settings.light_theme,
        Some(Appearance::Light.default_theme())
    );
    assert_eq!(view::themes(&state).dark, None);
}

#[test]
fn assign_sets_the_requested_appearance_and_saves_only_loaded() {
    let mut state = state_with(Settings::default());
    let effects = theme_msg(
        &mut state,
        ThemeMsg::Assign {
            appearance: Appearance::Dark,
            theme: Some(ThemeId::new("theme-3")),
        },
    );
    assert_eq!(state.settings.dark_theme, Some(ThemeId::new("theme-3")));
    assert_eq!(
        state.settings.light_theme,
        Some(Appearance::Light.default_theme())
    );
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);

    let effects = theme_msg(
        &mut state,
        ThemeMsg::Assign {
            appearance: Appearance::Light,
            theme: Some(ThemeId::new("theme-4")),
        },
    );
    assert_eq!(state.settings.dark_theme, Some(ThemeId::new("theme-3")));
    assert_eq!(state.settings.light_theme, Some(ThemeId::new("theme-4")));
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);

    let effects = theme_msg(
        &mut state,
        ThemeMsg::Assign {
            appearance: Appearance::Light,
            theme: None,
        },
    );
    assert!(state.settings.light_theme.is_none());
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);

    let mut idle = AppState::new();
    assert!(
        theme_msg(
            &mut idle,
            ThemeMsg::Assign {
                appearance: Appearance::Dark,
                theme: Some(ThemeId::new("theme-1")),
            }
        )
        .is_empty()
    );
    assert_eq!(
        idle.settings.dark_theme,
        Some(Appearance::Dark.default_theme())
    );
}

#[test]
fn only_save_assign_and_use_default_request_a_settings_save() {
    let mut state = state_with(Settings {
        themes: vec![theme("theme-1", "Uno", Appearance::Dark, &[])],
        ..Settings::default()
    });
    for message in [
        ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)),
        ThemeMsg::Rename("Nombre".to_string()),
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "#ff0000".to_string(),
        },
        ThemeMsg::Filter("acento".to_string()),
        ThemeMsg::ResetToken("reviu.accent".to_string()),
        ThemeMsg::Discard,
    ] {
        assert!(
            theme_msg(&mut state, message).is_empty(),
            "draft message wrote settings"
        );
    }
    for message in [
        ThemeMsg::Save,
        ThemeMsg::Assign {
            appearance: Appearance::Dark,
            theme: Some(ThemeId::new("theme-1")),
        },
        ThemeMsg::UseDefault,
    ] {
        theme_msg(
            &mut state,
            ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)),
        );
        theme_msg(&mut state, ThemeMsg::Rename("Guardable".to_string()));
        assert_eq!(
            theme_msg(&mut state, message),
            vec![Effect::SaveSettings(state.settings.clone())]
        );
    }
}

#[test]
fn draft_survives_a_project_load() {
    let mut state = state_with(Settings::default());
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Light)),
    );
    theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "#123456".to_string(),
        },
    );
    theme_msg(&mut state, ThemeMsg::Filter("acento".to_string()));
    let draft = state.theme_draft.clone();
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            Repo {
                root: PathBuf::from("/other"),
                name: "other".to_string(),
            },
            Vec::new(),
        ))),
    );
    assert_eq!(
        state.repo,
        Load::Ready(Repo {
            root: PathBuf::from("/other"),
            name: "other".to_string(),
        })
    );
    assert_eq!(state.theme_draft, draft);
    assert!(state.settings.themes.is_empty());
}

#[test]
fn resolution_falls_back_to_the_base_and_first_duplicate_wins() {
    let settings = Settings {
        themes: vec![
            theme("theme-1", "Uno", Appearance::Dark, &[]),
            theme("theme-1", "Duplicado", Appearance::Light, &[]),
            theme("theme-2", "Dos", Appearance::Light, &[]),
        ],
        dark_theme: Some(ThemeId::new("theme-1")),
        light_theme: Some(ThemeId::new("theme-1")),
        ..Settings::default()
    };
    let state = state_with(settings);
    let view = view::themes(&state);
    assert_eq!(view.dark, Some(ThemeId::new("theme-1")));
    assert_eq!(view.light, None);
    assert_eq!(view.custom.len(), 3);

    let state = state_with(Settings {
        themes: vec![theme("theme-1", "Uno", Appearance::Light, &[])],
        dark_theme: Some(ThemeId::new("theme-1")),
        light_theme: Some(ThemeId::new("missing")),
        ..Settings::default()
    });
    let view = view::themes(&state);
    assert_eq!(view.dark, None);
    assert_eq!(view.light, None);
    assert_eq!(view.custom.len(), 1);

    let state = state_with(Settings::default());
    let view = view::themes(&state);
    assert_eq!(view.dark, Some(Appearance::Dark.default_theme()));
    assert_eq!(view.light, Some(Appearance::Light.default_theme()));
}

#[test]
fn published_overrides_are_only_valid_catalog_tokens() {
    let mut state = state_with(Settings {
        themes: vec![theme(
            "theme-1",
            "Uno",
            Appearance::Dark,
            &[
                ("reviu.accent", "ABC"),
                ("reviu.window", "not-a-colour"),
                ("reviu.unknown", "#ffffff"),
            ],
        )],
        ..Settings::default()
    });
    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-1")));
    let view = view::themes(&state);
    assert_eq!(
        view.custom[0].tokens,
        BTreeMap::from([("reviu.accent".to_string(), "#aabbcc".to_string())])
    );
    let draft = view.draft.as_ref().expect("draft");
    assert_eq!(
        draft.tokens,
        BTreeMap::from([("reviu.accent".to_string(), "#aabbcc".to_string())])
    );
    let rows: Vec<_> = draft
        .groups
        .iter()
        .flat_map(|group| &group.tokens)
        .collect();
    let accent = rows
        .iter()
        .find(|row| row.name == "reviu.accent")
        .expect("accent");
    let window = rows
        .iter()
        .find(|row| row.name == "reviu.window")
        .expect("window");
    assert!(accent.overridden);
    assert!(!window.overridden);
    assert!(!rows.iter().any(|row| row.name == "reviu.unknown"));
    // Raw unknown and invalid tokens stay in the draft so saving does not drop them.
    let raw = &state.theme_draft.as_ref().expect("draft").theme.tokens;
    assert_eq!(raw["reviu.window"], "not-a-colour");
    assert_eq!(raw["reviu.unknown"], "#ffffff");
}

#[test]
fn filter_is_case_and_accent_insensitive_over_label_group_and_name() {
    let mut state = state_with(Settings::default());
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Dark)),
    );
    theme_msg(&mut state, ThemeMsg::Filter("TIPOGRAFIA".to_string()));
    let view = view::themes(&state);
    let draft = view.draft.expect("draft");
    assert_eq!(draft.filter, "TIPOGRAFIA");
    assert_eq!(
        draft
            .groups
            .iter()
            .map(|group| group.id)
            .collect::<Vec<_>>(),
        vec!["typography"]
    );
    assert!(draft.groups[0].tokens.len() > 5);

    theme_msg(&mut state, ThemeMsg::Filter("codigo".to_string()));
    let view = view::themes(&state);
    let draft = view.draft.expect("draft");
    let names: BTreeSet<&str> = draft
        .groups
        .iter()
        .flat_map(|group| group.tokens.iter().map(|row| row.name))
        .collect();
    assert!(names.contains("font.mono"));
    assert!(names.contains("reviu.font.line.code"));
    assert!(names.contains("reviu.syntax.comment"));
    assert!(!names.contains("font.sans"));

    theme_msg(&mut state, ThemeMsg::Filter("accent.soft".to_string()));
    let view = view::themes(&state);
    let draft = view.draft.expect("draft");
    assert_eq!(draft.groups.len(), 1);
    assert_eq!(draft.groups[0].id, "accent");
    assert_eq!(draft.groups[0].tokens.len(), 1);
    assert_eq!(draft.groups[0].tokens[0].name, "reviu.accent.soft");

    theme_msg(&mut state, ThemeMsg::Filter("zzzz-no-match".to_string()));
    let view = view::themes(&state);
    assert!(view.draft.expect("draft").groups.is_empty());
}

#[test]
fn draft_view_reports_name_errors_and_dirty_state() {
    let mut state = state_with(Settings {
        themes: vec![theme("theme-1", "Uno", Appearance::Dark, &[])],
        ..Settings::default()
    });
    theme_msg(&mut state, ThemeMsg::Edit(ThemeId::new("theme-1")));
    let view = view::themes(&state);
    let draft = view.draft.expect("draft");
    assert!(!draft.is_new);
    assert!(!draft.dirty);
    assert!(!draft.can_save, "nothing to save yet");
    assert_eq!(draft.name_error, None);

    theme_msg(&mut state, ThemeMsg::Rename("  ".to_string()));
    let view = view::themes(&state);
    let draft = view.draft.expect("draft");
    assert!(draft.dirty);
    assert!(!draft.can_save);
    assert!(draft.name_error.is_some());

    theme_msg(&mut state, ThemeMsg::Rename("Dos".to_string()));
    theme_msg(&mut state, ThemeMsg::Discard);
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Base(Appearance::Light)),
    );
    let view = view::themes(&state);
    let draft = view.draft.expect("draft");
    assert!(draft.is_new);
    assert!(draft.dirty);
    assert!(draft.can_save);
    theme_msg(&mut state, ThemeMsg::Rename("Zeron Dark".to_string()));
    let view = view::themes(&state);
    let draft = view.draft.expect("draft");
    assert_eq!(
        draft.name_error.as_deref(),
        Some("Ya existe un tema con ese nombre")
    );
    assert!(!draft.can_save);
}

#[test]
fn create_from_an_included_theme_copies_its_base_tokens_and_free_name() {
    let included = included_themes()
        .iter()
        .find(|theme| theme.id.as_str() == "tokyo-night")
        .expect("tokyo-night included");
    let mut state = state_with(Settings {
        themes: vec![theme("theme-1", "Tokyo Night copia", Appearance::Dark, &[])],
        ..Settings::default()
    });
    assert!(
        theme_msg(
            &mut state,
            ThemeMsg::Create(ThemeSource::Included(included.id.clone()))
        )
        .is_empty()
    );
    let draft = draft(&state);
    assert_eq!(draft.theme.base, included.base);
    assert_eq!(draft.theme.tokens, included.tokens);
    assert_eq!(draft.theme.name, "Tokyo Night copia 2");
    assert!(draft.saved.is_none());

    theme_msg(&mut state, ThemeMsg::Discard);
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Included(ThemeId::new("missing"))),
    );
    assert!(state.theme_draft.is_none());

    // An included theme a custom one stands in for is not a source either.
    let mut state = state_with(Settings {
        themes: vec![theme("tokyo-night", "Mine", Appearance::Dark, &[])],
        ..Settings::default()
    });
    theme_msg(
        &mut state,
        ThemeMsg::Create(ThemeSource::Included(ThemeId::new("tokyo-night"))),
    );
    assert!(state.theme_draft.is_none());
}

#[test]
fn an_assigned_included_id_resolves_for_its_appearance_and_custom_same_id_wins() {
    let included = included_themes()
        .iter()
        .find(|theme| theme.id.as_str() == "tokyo-night")
        .expect("tokyo-night included");
    assert_eq!(included.base, Appearance::Dark);
    let state = state_with(Settings {
        dark_theme: Some(included.id.clone()),
        light_theme: Some(included.id.clone()),
        ..Settings::default()
    });
    let view = view::themes(&state);
    assert_eq!(view.dark, Some(included.id.clone()));
    assert_eq!(view.light, None);

    let state = state_with(Settings {
        themes: vec![theme("tokyo-night", "Mine", Appearance::Light, &[])],
        dark_theme: Some(ThemeId::new("tokyo-night")),
        light_theme: Some(ThemeId::new("tokyo-night")),
        ..Settings::default()
    });
    let view = view::themes(&state);
    assert_eq!(view.dark, None, "the custom theme with the same id decides");
    assert_eq!(view.light, Some(ThemeId::new("tokyo-night")));
    // The picker offers one theme under an id, so the included one steps aside.
    assert!(offered_included_themes(&state.settings.themes).all(|theme| theme.id != included.id));
    assert_eq!(
        offered_included_themes(&state.settings.themes).count(),
        included_themes().len() - 1
    );
    assert_eq!(
        offered_included_themes(&[]).count(),
        included_themes().len()
    );
}

#[test]
fn included_theme_names_are_rejected_as_custom_names() {
    let included = included_themes()
        .iter()
        .find(|theme| theme.id.as_str() == "tokyo-night")
        .expect("tokyo-night included");
    assert_eq!(
        check_theme_name(included.name, &[], None),
        Err(ThemeNameError::Duplicate)
    );
    assert_eq!(
        check_theme_name(&included.name.to_uppercase(), &[], None),
        Err(ThemeNameError::Duplicate)
    );
}

#[test]
fn a_theme_saved_under_an_included_name_keeps_it_while_its_tokens_change() {
    let saved = ThemeId::new("theme-1");
    let themes = vec![
        theme("theme-1", "Tokyo Night", Appearance::Dark, &[]),
        theme("theme-2", "Otro", Appearance::Dark, &[]),
    ];
    assert_eq!(
        check_theme_name(" tokyo night ", &themes, Some(&saved)),
        Ok("tokyo night".to_string())
    );
    assert_eq!(
        check_theme_name("Nord", &themes, Some(&saved)),
        Err(ThemeNameError::Duplicate),
        "renaming to another included name stays refused"
    );
    assert_eq!(
        check_theme_name("Tokyo Night", &themes, Some(&ThemeId::new("theme-2"))),
        Err(ThemeNameError::Duplicate),
        "another theme cannot take it"
    );

    let mut state = state_with(Settings {
        themes,
        ..Settings::default()
    });
    theme_msg(&mut state, ThemeMsg::Edit(saved));
    theme_msg(
        &mut state,
        ThemeMsg::SetToken {
            token: "reviu.accent".to_string(),
            value: "#ff0000".to_string(),
        },
    );
    let draft_view = view::themes(&state).draft.expect("draft");
    assert_eq!(draft_view.name_error, None);
    assert!(draft_view.can_save);
    let effects = theme_msg(&mut state, ThemeMsg::Save);
    assert_eq!(effects, vec![Effect::SaveSettings(state.settings.clone())]);
    assert_eq!(state.settings.themes[0].name, "Tokyo Night");
    assert_eq!(state.settings.themes[0].tokens["reviu.accent"], "#ff0000");
}

#[test]
fn the_picker_lists_each_appearance_by_name_whoever_made_the_theme() {
    use view::OfferedTheme::{Base, Custom, Included};

    let included = |id: &str| Included(ThemeId::new(id));
    let custom = |id: &str| Custom(ThemeId::new(id));
    let themes = [
        theme("theme-1", "Zulú", Appearance::Dark, &[]),
        theme("theme-2", "Ámbar", Appearance::Light, &[]),
        theme("theme-3", " nord propio", Appearance::Dark, &[]),
        theme("theme-4", "Écru", Appearance::Dark, &[]),
        // Stands in for the included theme under its id, and sorts by its own name.
        theme("dracula", "Vampiro", Appearance::Dark, &[]),
    ];
    assert_eq!(
        view::offered_themes(&themes, Appearance::Dark),
        [
            included("reviu-dark"),
            included("catppuccin-mocha"),
            custom("theme-4"),
            included("github-dark"),
            included("gruvbox-dark"),
            included("nord"),
            custom("theme-3"),
            included("one-dark"),
            included("solarized-dark"),
            included("tokyo-night"),
            custom("dracula"),
            Base,
            custom("theme-1"),
        ]
    );
    assert_eq!(
        view::offered_themes(&themes, Appearance::Light),
        [
            included("reviu-light"),
            custom("theme-2"),
            included("catppuccin-latte"),
            included("everforest-light"),
            Base,
            included("gruvbox-light"),
            included("one-light"),
            included("solarized-light"),
            included("tokyo-night-day"),
        ]
    );

    // A custom theme holding the default id leads in its place.
    let standing_in = [theme("reviu-dark", "Zzz", Appearance::Dark, &[])];
    let offered = view::offered_themes(&standing_in, Appearance::Dark);
    assert_eq!(offered.first(), Some(&custom("reviu-dark")));
    assert!(!offered.contains(&included("reviu-dark")));
}
