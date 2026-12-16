use reviu_core::domain::settings::{DiffLayout, Settings, ThemeChoice};

#[test]
fn settings_default_to_system_unified_and_visibility_switches_off() {
    let settings = Settings::default();
    assert_eq!(settings.theme, ThemeChoice::System);
    assert_eq!(settings.layout, DiffLayout::Unified);
    assert!(!settings.compact_headers);
    assert!(!settings.hide_generated);
    assert!(!settings.hide_lockfiles);
    assert!(!settings.hide_empty);
}

#[test]
fn settings_serialize_in_snake_case_and_default_missing_fields() {
    let settings = Settings::default();
    assert_eq!(
        serde_json::to_string(&settings).unwrap(),
        r#"{"theme":"system","layout":"unified","compact_headers":false,"hide_generated":false,"hide_lockfiles":false,"hide_empty":false}"#
    );

    let only_theme: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
    assert_eq!(only_theme.theme, ThemeChoice::Dark);
    assert_eq!(only_theme.layout, DiffLayout::Unified);
    assert!(!only_theme.compact_headers);
    assert!(!only_theme.hide_generated);
    assert!(!only_theme.hide_lockfiles);
    assert!(!only_theme.hide_empty);

    let only_layout: Settings = serde_json::from_str(r#"{"layout":"split"}"#).unwrap();
    assert_eq!(only_layout.theme, ThemeChoice::System);
    assert_eq!(only_layout.layout, DiffLayout::Split);

    let round_trip: Settings = serde_json::from_str(
        r#"{"theme":"light","layout":"split","compact_headers":true,"hide_generated":true,"hide_lockfiles":true,"hide_empty":true}"#,
    )
    .unwrap();
    assert_eq!(round_trip.theme, ThemeChoice::Light);
    assert_eq!(round_trip.layout, DiffLayout::Split);
    assert!(round_trip.compact_headers);
    assert!(round_trip.hide_generated);
    assert!(round_trip.hide_lockfiles);
    assert!(round_trip.hide_empty);
}

#[test]
fn settings_reject_unknown_fields() {
    assert!(serde_json::from_str::<Settings>(r#"{"theme":"dark","draftz":true}"#).is_err());
}

#[test]
fn hide_switches_match_lockfile_and_generated_path_patterns() {
    let default = Settings::default();
    assert!(!default.hides_file("Cargo.lock"));
    assert!(!default.hides_file("dist/app.js"));

    let lockfiles = Settings {
        hide_lockfiles: true,
        ..Settings::default()
    };
    for path in [
        "package-lock.json",
        "npm-shrinkwrap.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
        "deno.lock",
        "Cargo.lock",
        "Gemfile.lock",
        "poetry.lock",
        "Pipfile.lock",
        "uv.lock",
        "pdm.lock",
        "composer.lock",
        "go.sum",
        "mix.lock",
        "pubspec.lock",
        "Podfile.lock",
        "Package.resolved",
        "packages.lock.json",
        "flake.lock",
        "gradle.lockfile",
        "web/package-lock.json",
        "nested/Cargo.lock",
    ] {
        assert!(lockfiles.hides_file(path), "{path}");
    }
    for path in ["Cargo.toml", "lockfile.txt", "src/main.rs"] {
        assert!(!lockfiles.hides_file(path), "{path}");
    }

    let generated = Settings {
        hide_generated: true,
        ..Settings::default()
    };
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
    ] {
        assert!(generated.hides_file(path), "{path}");
    }
    for path in [
        "src/main.rs",
        "README.md",
        "generated.ts",
        "generated.txt",
        "src/mygenerated/model.ts",
        "distribution/app.js",
        "builder/app.js",
    ] {
        assert!(!generated.hides_file(path), "{path}");
    }
}
