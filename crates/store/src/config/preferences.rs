use reviu_core::domain::markdown::MarkdownView;
use reviu_core::domain::settings::{DiffLayout, Settings, TestBody, ThemeChoice};
use reviu_core::ports::PortError;
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use super::FileConfigStore;

impl FileConfigStore {
    pub(crate) fn load_preferences(&self) -> Result<Option<Settings>, PortError> {
        self.preferences(&self.read()?.0)
    }

    fn table<'a>(
        &self,
        empty: &'a Table,
        item: Option<&'a Item>,
        key: &str,
    ) -> Result<&'a dyn TableLike, PortError> {
        match item {
            None => Ok(empty),
            Some(item) => item
                .as_table_like()
                .ok_or_else(|| self.invalid(&format!("{key} must be a table"))),
        }
    }

    pub(super) fn preferences(&self, doc: &DocumentMut) -> Result<Option<Settings>, PortError> {
        let mut settings = Settings::default();
        let defaults = Settings::default();
        let empty = Table::new();

        let code = self.table(&empty, doc.get("code"), "code")?;
        let visibility = self.table(&empty, doc.get("visibility"), "visibility")?;
        let hide = self.table(&empty, visibility.get("hide"), "visibility.hide")?;
        let guide = self.table(&empty, doc.get("guide"), "guide")?;
        let mut owns = false;
        let mut flag = |item: Option<&Item>, key: &str, default| {
            item.map_or(Ok(default), |item| {
                owns = true;
                item.as_bool()
                    .ok_or_else(|| self.invalid(&format!("{key} must be true or false")))
            })
        };
        settings.theme = match doc.get("theme").map(Item::as_str) {
            None => defaults.theme,
            Some(Some("system")) => ThemeChoice::System,
            Some(Some("dark")) => ThemeChoice::Dark,
            Some(Some("light")) => ThemeChoice::Light,
            _ => return Err(self.invalid("theme must be system, dark or light")),
        };
        settings.layout = match code.get("layout").map(Item::as_str) {
            None => defaults.layout,
            Some(Some("unified")) => DiffLayout::Unified,
            Some(Some("split")) => DiffLayout::Split,
            _ => return Err(self.invalid("code.layout must be unified or split")),
        };
        settings.wrap_code = flag(code.get("wrap"), "code.wrap", defaults.wrap_code)?;
        settings.strip_test_indent = flag(
            code.get("strip_test_indent"),
            "code.strip_test_indent",
            defaults.strip_test_indent,
        )?;
        settings.compact_headers = flag(
            code.get("compact_actions"),
            "code.compact_actions",
            defaults.compact_headers,
        )?;
        settings.set_apart = flag(
            visibility.get("set_apart"),
            "visibility.set_apart",
            defaults.set_apart,
        )?;
        settings.simplified_tests = flag(
            visibility.get("simplified_tests"),
            "visibility.simplified_tests",
            defaults.simplified_tests,
        )?;
        settings.hide_empty = flag(
            visibility.get("hide_empty_workspaces"),
            "visibility.hide_empty_workspaces",
            defaults.hide_empty,
        )?;
        let mut hidden =
            |key: &str, default| flag(hide.get(key), &format!("visibility.hide.{key}"), default);
        settings.files.tests = hidden("tests", defaults.files.tests)?;
        settings.files.lockfiles = hidden("lockfiles", defaults.files.lockfiles)?;
        settings.files.generated = hidden("generated", defaults.files.generated)?;
        settings.files.vendored = hidden("vendored", defaults.files.vendored)?;
        settings.files.agent_config = hidden("agent_config", defaults.files.agent_config)?;
        if let Some(item) = code.get("markdown") {
            owns = true;
            settings.markdown_view = item
                .as_str()
                .and_then(MarkdownView::parse)
                .ok_or_else(|| self.invalid("code.markdown must be formatted or text"))?;
        }
        if let Some(item) = visibility.get("test_body") {
            owns = true;
            settings.test_body = item
                .as_str()
                .and_then(TestBody::parse)
                .ok_or_else(|| self.invalid("visibility.test_body must be changes or full"))?;
        }
        settings.large_diff_lines = match visibility.get("large_diff_lines") {
            None => defaults.large_diff_lines,
            Some(item) => item
                .as_integer()
                .and_then(|lines| u32::try_from(lines).ok())
                .ok_or_else(|| {
                    self.invalid("visibility.large_diff_lines must be a non-negative integer")
                })?,
        };
        settings.guide_days = match guide.get("keep_days") {
            None => defaults.guide_days,
            Some(item) => item
                .as_integer()
                .filter(|days| *days >= 0)
                .ok_or_else(|| self.invalid("guide.keep_days must be a non-negative integer"))?
                .min(365) as u32,
        };
        settings.guide_rules = match guide.get("rules") {
            None => defaults.guide_rules,
            Some(item) => item
                .as_str()
                .ok_or_else(|| self.invalid("guide.rules must be a string"))?
                .replace("\r\n", "\n"),
        };
        owns |= doc.contains_key("theme")
            || code.contains_key("layout")
            || visibility.contains_key("large_diff_lines")
            || guide.contains_key("keep_days")
            || guide.contains_key("rules");
        Ok(owns.then_some(settings))
    }

    pub(crate) fn save_preferences(&self, settings: &Settings) -> Result<(), PortError> {
        let _lock = self.lock()?;
        let (mut doc, crlf) = self.read_for_write()?;
        let root = doc.as_table_mut();
        set(
            root,
            "theme",
            match settings.theme {
                ThemeChoice::System => "system",
                ThemeChoice::Dark => "dark",
                ThemeChoice::Light => "light",
            },
        );
        let code = section(root, "code")?;
        set(
            code,
            "layout",
            match settings.layout {
                DiffLayout::Unified => "unified",
                DiffLayout::Split => "split",
            },
        );
        set(code, "wrap", settings.wrap_code);
        if settings.markdown_view == MarkdownView::default() {
            code.remove("markdown");
        } else {
            set(code, "markdown", settings.markdown_view.as_str());
        }
        if settings.strip_test_indent {
            set(code, "strip_test_indent", true);
        } else {
            code.remove("strip_test_indent");
        }
        set(code, "compact_actions", settings.compact_headers);
        let visibility = section(root, "visibility")?;
        set(visibility, "set_apart", settings.set_apart);
        set(visibility, "simplified_tests", settings.simplified_tests);
        if settings.test_body == TestBody::default() {
            visibility.remove("test_body");
        } else {
            set(visibility, "test_body", settings.test_body.as_str());
        }
        set(visibility, "hide_empty_workspaces", settings.hide_empty);
        set(
            visibility,
            "large_diff_lines",
            i64::from(settings.large_diff_lines),
        );
        let hide = section(visibility, "hide")?;
        set(hide, "tests", settings.files.tests);
        set(hide, "lockfiles", settings.files.lockfiles);
        set(hide, "generated", settings.files.generated);
        set(hide, "vendored", settings.files.vendored);
        set(hide, "agent_config", settings.files.agent_config);
        let guide = section(root, "guide")?;
        set(guide, "keep_days", i64::from(settings.guide_days.min(365)));
        set(guide, "rules", settings.guide_rules.as_str());
        self.write(doc, crlf)
    }
}

fn section<'a>(
    parent: &'a mut dyn TableLike,
    key: &str,
) -> Result<&'a mut dyn TableLike, PortError> {
    if !parent.contains_key(key) {
        parent.insert(key, Item::Table(Table::new()));
    }
    parent
        .get_mut(key)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| PortError::InvalidData(format!("{key} must be a table")))
}

fn set(table: &mut dyn TableLike, key: &str, value: impl Into<Value>) {
    let mut value = value.into();
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        *value.decor_mut() = old.decor().clone();
        *old = value;
    } else {
        table.insert(key, Item::Value(value));
    }
}
