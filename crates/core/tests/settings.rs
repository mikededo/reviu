use reviu_core::domain::settings::{
    DiffLayout, FileKind, FileRule, FileRules, Settings, ThemeChoice, file_kind,
};
use reviu_core::domain::theme::Appearance;

#[test]
fn settings_default_to_system_unified_and_file_rules_apart() {
    let settings = Settings::default();
    assert_eq!(settings.theme, ThemeChoice::System);
    assert_eq!(settings.layout, DiffLayout::Unified);
    assert!(!settings.compact_headers);
    assert!(!settings.hide_empty);
    assert!(settings.files.generated);
    assert!(settings.files.lockfiles);
    assert!(settings.files.vendored);
    assert!(!settings.files.agent_config);
    assert!(!settings.files.tests);
    assert_eq!(settings.guide_rules, "");
    assert_eq!(settings.guide_days, 14);
}

#[test]
fn settings_serialize_in_snake_case_and_default_missing_fields() {
    let settings = Settings::default();
    assert_eq!(
        serde_json::to_string(&settings).unwrap(),
        r#"{"theme":"system","layout":"unified","compact_headers":false,"hide_empty":false,"files":{"generated":true,"lockfiles":true,"vendored":true,"agent_config":false,"tests":false},"set_apart":true,"simplified_tests":true,"guide_rules":"","guide_days":14}"#
    );

    let only_theme: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
    assert_eq!(only_theme.theme, ThemeChoice::Dark);
    assert_eq!(only_theme.layout, DiffLayout::Unified);
    assert_eq!(only_theme.files, FileRules::default());
    assert_eq!(only_theme.guide_days, 14);
    assert_eq!(
        only_theme.dark_theme,
        Some(Appearance::Dark.default_theme())
    );
    assert_eq!(
        only_theme.light_theme,
        Some(Appearance::Light.default_theme())
    );

    let base: Settings = serde_json::from_str(r#"{"dark_theme":null,"light_theme":null}"#).unwrap();
    assert_eq!(base.dark_theme, None);
    assert_eq!(base.light_theme, None);

    let round_trip: Settings = serde_json::from_str(
        r#"{"theme":"light","layout":"split","compact_headers":true,"hide_empty":true,"files":{"generated":"show","lockfiles":"fold","vendored":"apart","agent_config":"fold","tests":"show"},"guide_rules":"Español","guide_days":30}"#,
    )
    .unwrap();
    assert_eq!(round_trip.theme, ThemeChoice::Light);
    assert_eq!(round_trip.layout, DiffLayout::Split);
    assert!(round_trip.compact_headers);
    assert!(round_trip.hide_empty);
    assert!(!round_trip.files.generated);
    assert!(!round_trip.files.lockfiles);
    assert!(round_trip.files.vendored);
    assert!(!round_trip.files.agent_config);
    assert!(!round_trip.files.tests);
    assert_eq!(round_trip.guide_rules, "Español");
    assert_eq!(round_trip.guide_days, 30);
    let written = serde_json::to_string(&round_trip).unwrap();
    assert!(!written.contains("hide_generated"));
    assert!(!written.contains("hide_lockfiles"));
}

#[test]
fn settings_read_legacy_visibility_booleans_without_writing_them() {
    let legacy: Settings = serde_json::from_str(
        r#"{"theme":"light","layout":"split","compact_headers":true,"hide_generated":true,"hide_lockfiles":false,"hide_empty":true}"#,
    )
    .unwrap();
    assert_eq!(legacy.theme, ThemeChoice::Light);
    assert_eq!(legacy.layout, DiffLayout::Split);
    assert!(legacy.compact_headers);
    assert!(legacy.hide_empty);
    assert!(!legacy.files.lockfiles && legacy.files.generated);
    let written = serde_json::to_string(&legacy).unwrap();
    assert!(!written.contains("hide_generated"));
    assert!(!written.contains("hide_lockfiles"));

    let with_files: Settings = serde_json::from_str(
        r#"{"hide_generated":true,"hide_lockfiles":true,"files":{"generated":"show","lockfiles":"fold"},"guide_days":900}"#,
    )
    .unwrap();
    assert_eq!(
        with_files.files,
        FileRules {
            generated: false,
            lockfiles: false,
            ..FileRules::default()
        }
    );
    assert_eq!(with_files.guide_days, 365);
}

#[test]
fn recent_choices_are_stored_only_when_they_differ_from_the_default() {
    let chosen = Settings {
        guide_rail_open: true,
        comments_panel_width: Some(544),
        sidebar_width: Some(312),
        files_width: Some(376),
        wrap_code: false,
        ..Settings::default()
    };
    let json = serde_json::to_string(&chosen).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), chosen);
    let default = serde_json::to_string(&Settings::default()).unwrap();
    assert!(!default.contains("guide_rail_open") && !default.contains("wrap_code"));
    assert!(
        !default.contains("comments_panel_width")
            && !default.contains("sidebar_width")
            && !default.contains("files_width")
    );
}

#[test]
fn stored_pane_widths_are_clamped_to_the_valid_range() {
    let settings: Settings =
        serde_json::from_str(r#"{"sidebar_width":0,"files_width":999}"#).unwrap();
    assert_eq!(settings.sidebar_width, Some(180));
    assert_eq!(settings.files_width, Some(560));
}

#[test]
fn settings_reject_unknown_fields_and_keep_zero_guide_days() {
    assert!(serde_json::from_str::<Settings>(r#"{"theme":"dark","draftz":true}"#).is_err());
    let zero: Settings = serde_json::from_str(r#"{"guide_days":0}"#).unwrap();
    assert_eq!(zero.guide_days, 0);
}

#[test]
fn file_kinds_match_patterns_with_precedence() {
    for path in [
        "package-lock.json",
        "Cargo.lock",
        "web/package-lock.json",
        "nested/Cargo.lock",
        "node_modules/pkg/Cargo.lock",
        "tests/Cargo.lock",
    ] {
        assert_eq!(file_kind(path), Some(FileKind::Lockfile), "{path}");
    }
    for path in [
        "src/schema.generated.rs",
        "src/schema.gen.rs",
        "lib/model.g.dart",
        "lib/model.freezed.dart",
        "api/service.pb.go",
        "api/service.pb.cc",
        "api/service.pb.h",
        "proto/service_pb2.py",
        "proto/service_pb2_grpc.py",
        "web/app.min.js",
        "web/app.min.css",
        "web/app.js.map",
        "web/app.bundle.js",
        "types/index.d.ts.map",
        "web/app.snap.js",
        "types/app.tsbuildinfo",
        "schema.graphql.json",
        "graphql.schema.json",
        "__generated__/schema.ts",
        "src/generated/model.ts",
        ".generated/model.ts",
        "dist/app.js",
        "packages/web/dist/app.js",
        "build/app.js",
        "out/app.js",
        "src/out/nested/app.js",
        "node_modules/pkg/dist/app.js",
        "tests/generated/app.js",
    ] {
        assert_eq!(file_kind(path), Some(FileKind::Generated), "{path}");
    }
    for path in [
        "vendor/lib.rs",
        "node_modules/pkg/index.js",
        "third_party/foo.c",
        "Pods/Foo/bar.m",
        ".yarn/sdks/typescript.js",
        "apps/web/vendor/lib.rs",
    ] {
        assert_eq!(file_kind(path), Some(FileKind::Vendored), "{path}");
    }
    for path in [
        "AGENTS.md",
        "CLAUDE.md",
        "GEMINI.md",
        ".cursorrules",
        "docs/copilot-instructions.md",
        ".claude/settings.json",
        ".cursor/mcp.json",
        ".agents/rules.md",
        ".codex/config.toml",
        ".windsurf/rules.md",
        "apps/web/.claude/a.test.ts",
    ] {
        assert_eq!(file_kind(path), Some(FileKind::AgentConfig), "{path}");
    }
    for path in [
        "tests/helper.rs",
        "test/a.js",
        "__tests__/a.js",
        "spec/a.rb",
        "e2e/flow.ts",
        "__fixtures__/data.json",
        "fixtures/a.json",
        "__snapshots__/a.snap",
        "src/card.test.ts",
        "src/card.spec.tsx",
        "src/card_test.rs",
        "test_card.py",
        "snapshots/a.snap",
    ] {
        assert_eq!(file_kind(path), Some(FileKind::Test), "{path}");
    }
    for path in [
        "src/main.rs",
        "README.md",
        "Cargo.toml",
        "src/fixture.rs",
        "src/testing.rs",
        "vendor.rs",
        "distribution/app.js",
    ] {
        assert_eq!(file_kind(path), None, "{path}");
    }
}

#[test]
fn rule_for_uses_file_kind_and_show_when_unknown() {
    let default = Settings::default();
    assert_eq!(default.rule_for("Cargo.lock"), FileRule::Apart);
    assert_eq!(default.rule_for("dist/app.js"), FileRule::Apart);
    assert_eq!(default.rule_for("vendor/a.rs"), FileRule::Apart);
    assert_eq!(default.rule_for("AGENTS.md"), FileRule::Show);
    assert_eq!(default.rule_for("src/card.test.ts"), FileRule::Show);
    assert_eq!(default.rule_for("src/main.rs"), FileRule::Show);

    for (kind, path) in [
        (FileKind::Test, "tests/a.rs"),
        (FileKind::Lockfile, "Cargo.lock"),
        (FileKind::Generated, "dist/app.js"),
        (FileKind::Vendored, "node_modules/a.js"),
        (FileKind::AgentConfig, "AGENTS.md"),
    ] {
        for (hidden, set_apart, rule) in [
            (false, false, FileRule::Show),
            (false, true, FileRule::Show),
            (true, false, FileRule::Fold),
            (true, true, FileRule::Apart),
        ] {
            let mut custom = Settings {
                set_apart,
                ..Settings::default()
            };
            custom.files.set(kind, hidden);
            assert_eq!(custom.rule_for(path), rule);
            assert_eq!(custom.hides_file(path), rule == FileRule::Apart);
        }
    }
}

#[test]
fn known_projects_round_trip_and_are_left_out_when_empty() {
    let chosen = Settings {
        projects: vec![reviu_core::domain::workspace::Repo {
            root: std::path::PathBuf::from("/src/lim"),
            name: "lim".to_string(),
        }],
        ..Settings::default()
    };
    let json = serde_json::to_string(&chosen).unwrap();
    assert!(json.contains(r#""projects":[{"root":"/src/lim","name":"lim"}]"#));
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), chosen);
    assert!(
        !serde_json::to_string(&Settings::default())
            .unwrap()
            .contains("projects")
    );
}
