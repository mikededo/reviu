use std::path::Path;

use reviu_core::app::state::{AppState, Effect, Msg, update};
use reviu_core::domain::files::FileText;
use reviu_core::domain::markdown::{
    Destination, MAX_RENDER_BYTES, MAX_RENDER_LINE_CHARS, MAX_RENDER_LINES, MAX_TABLE_CELLS,
    MAX_TABLE_COLUMNS, MarkdownView, destination, fits_file, is_markdown_path, split_front_matter,
    tables_fit,
};
use reviu_core::domain::settings::Settings;

#[test]
fn changing_the_markdown_preference_requests_persistence_only_on_change() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(&mut state, Msg::SetMarkdownView(MarkdownView::Text));
    assert!(
        matches!(effects.as_slice(), [Effect::SaveSettings(settings)]
        if settings.markdown_view == MarkdownView::Text)
    );
    assert!(update(&mut state, Msg::SetMarkdownView(MarkdownView::Text)).is_empty());
}

#[test]
fn formatted_files_have_independent_byte_line_and_column_limits() {
    assert!(is_markdown_path("README.md"));
    assert!(is_markdown_path("docs/Guide.MARKDOWN"));
    assert!(!is_markdown_path("docs/readme.mdx"));
    assert!(!is_markdown_path("src/main.rs"));
    let row = "a".repeat(MAX_RENDER_LINE_CHARS - 1) + "\n";
    let exact = row.repeat(MAX_RENDER_BYTES / row.len()) + &row[..MAX_RENDER_BYTES % row.len()];
    let too_many_bytes = exact.clone() + "b";
    let exact_lines = "a\n".repeat(MAX_RENDER_LINES - 1) + "a";
    assert!(fits_file(&FileText::new(exact)));
    assert!(!fits_file(&FileText::new(too_many_bytes)));
    assert!(fits_file(&FileText::new(exact_lines.clone())));
    assert!(!fits_file(&FileText::new(exact_lines + "\nb")));
    assert!(fits_file(&FileText::new("á".repeat(MAX_RENDER_LINE_CHARS))));
    assert!(!fits_file(&FileText::new(
        "á".repeat(MAX_RENDER_LINE_CHARS + 1)
    )));
}

#[test]
fn tables_count_the_cells_the_parser_fills_in() {
    let table = |columns: usize, rows: usize| {
        format!(
            "{}|\n{}|\n{}",
            "| a ".repeat(columns),
            "|---".repeat(columns),
            "| b\n".repeat(rows)
        )
    };
    assert!(tables_fit(&table(MAX_TABLE_COLUMNS, 100), MAX_TABLE_CELLS));
    assert!(tables_fit(&table(3, 5_000), MAX_TABLE_CELLS));
    assert!(!tables_fit(
        &table(MAX_TABLE_COLUMNS + 1, 1),
        MAX_TABLE_CELLS
    ));
    let rows = MAX_TABLE_CELLS / MAX_TABLE_COLUMNS;
    assert!(!tables_fit(
        &table(MAX_TABLE_COLUMNS, rows),
        MAX_TABLE_CELLS
    ));
    let quoted: String = table(MAX_TABLE_COLUMNS, rows)
        .lines()
        .map(|line| format!("> {line}\n"))
        .collect();
    assert!(!tables_fit(&quoted, MAX_TABLE_CELLS));
    let apart = format!("{}\n\n", table(3, 2)) + &"prose\n".repeat(MAX_TABLE_CELLS);
    assert!(tables_fit(&apart, MAX_TABLE_CELLS));
}

#[test]
fn front_matter_requires_a_first_property_and_a_closer() {
    let (front, body) = split_front_matter("---\ntitle: Hola\ntags: [a]\n---\n# Real\n");
    assert_eq!(front, Some("title: Hola\ntags: [a]"));
    assert_eq!(body, "# Real\n");
    let (front, body) = split_front_matter("---\r\ntitle: Hola\r\n...\r\nBody\r\n");
    assert_eq!(front, Some("title: Hola"));
    assert_eq!(body, "Body\r\n");
    for text in [
        "---\n# Not YAML\n---\n",
        "---\ntitle: no closer\n",
        "---\n\ntitle: too late\n---",
        "# Title\n",
    ] {
        assert_eq!(split_front_matter(text), (None, text));
    }
}

#[test]
fn destination_rejects_controls_absolute_paths_and_unknown_protocols() {
    assert!(
        matches!(destination("docs/guide.md", "./one%20note.md#anchor"),
        Some(Destination::Local(path)) if path == Path::new("docs/./one note.md"))
    );
    assert!(matches!(destination("docs/guide.md", "../README.md"),
        Some(Destination::Local(path)) if path == Path::new("docs/../README.md")));
    for target in ["https://example.test/guide", "HTTP://example.test/guide"] {
        assert!(matches!(destination("", target), Some(Destination::Web(url)) if url == target));
    }
    for target in [
        "/absolute",
        "%2Fabsolute",
        "//host/path",
        "file:///file",
        "javascript:alert(1)",
        "mailto:a@example.test",
        "https:///path",
        "https://",
        "https://example.test/a\nb",
        "https://example.test/%0Db",
        "page.md#%C2%85",
        "bad%00name.md",
        "bad%7Fname.md",
    ] {
        assert!(destination("docs/guide.md", target).is_none(), "{target:?}");
    }
}
