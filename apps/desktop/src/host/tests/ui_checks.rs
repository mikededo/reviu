use std::path::{Path, PathBuf};

use zgx_script::{check, lint};

#[test]
fn luau_views_pass_zgx_lint() {
    let report = lint::lint(&[ui_dir()]).expect("linting Reviu's Luau views");
    assert_clean(report);
}

#[test]
fn luau_views_pass_strict_type_check() {
    let report = check::check(&[ui_dir()], &check::Options::default())
        .unwrap_or_else(|error| panic!("type checking Reviu's Luau views: {error}"));
    assert_clean(report);
}

/// zgx reads luau-lsp's output and not its exit status, so an analyzer that
/// starts and reports nothing would leave the views looking clean.
#[test]
fn the_type_checker_reports_a_known_type_error() {
    let scripts = tempfile::tempdir().expect("a directory for the probe script");
    std::fs::write(
        scripts.path().join("probe.luau"),
        "--!strict\nlocal count: number = \"one\"\nreturn count\n",
    )
    .expect("writing the probe script");

    let report = check::check(&[scripts.path().to_path_buf()], &check::Options::default())
        .unwrap_or_else(|error| panic!("type checking the probe script: {error}"));

    assert_eq!(report.errors(), 1, "{:?}", report.diagnostics);
}

fn ui_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("ui")
}

fn assert_clean(report: check::Report) {
    if !report.diagnostics.is_empty() {
        let diagnostics = report
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        panic!(
            "{} errors and {} warnings in {} Luau files checked:\n{diagnostics}",
            report.errors(),
            report.warnings(),
            report.files
        );
    }
}
