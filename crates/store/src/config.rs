use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use reviu_core::domain::config::Config;
use reviu_core::ports::{ConfigStore, PortError};
use toml_edit::{Array, DocumentMut, Item, RawString, Value};

use super::write_atomic;

const PROJECTS: &str = "projects";

pub struct FileConfigStore {
    path: PathBuf,
    home: Option<PathBuf>,
}

impl FileConfigStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            home: env::var_os("HOME").map(PathBuf::from),
        }
    }

    fn read(&self) -> Result<(DocumentMut, bool), PortError> {
        match fs::read_to_string(&self.path) {
            Ok(text) => {
                let crlf = text.contains('\n')
                    && text
                        .split_inclusive('\n')
                        .all(|line| !line.ends_with('\n') || line.ends_with("\r\n"));
                let doc = text
                    .parse::<DocumentMut>()
                    .map_err(|error| self.invalid(&error.to_string()))?;
                Ok((doc, crlf))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok((DocumentMut::new(), false)),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&self, doc: DocumentMut, crlf: bool) -> Result<(), PortError> {
        let text = doc.to_string();
        let text = if crlf {
            text.replace('\n', "\r\n")
        } else {
            text
        };
        write_atomic(&self.path, &text)
    }

    fn invalid(&self, detail: &str) -> PortError {
        PortError::InvalidData(format!("{}: {detail}", self.path.display()))
    }

    fn paths(&self, doc: &DocumentMut, key: &str) -> Result<Vec<PathBuf>, PortError> {
        let Some(item) = doc.get(key) else {
            return Ok(Vec::new());
        };
        let array = item
            .as_array()
            .ok_or_else(|| self.invalid(&format!("{key} must be an array")))?;
        array
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(|value| self.expand(Path::new(value)))
                    .ok_or_else(|| self.invalid(&format!("{key} entries must be paths")))
            })
            .collect()
    }

    fn app(&self, doc: &DocumentMut, key: &str) -> Result<Option<String>, PortError> {
        doc.get(key)
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| self.invalid(&format!("{key} must be an app name")))
            })
            .transpose()
    }

    fn expand(&self, path: &Path) -> PathBuf {
        if let (Ok(rest), Some(home)) = (path.strip_prefix("~"), &self.home) {
            home.join(rest)
        } else {
            path.to_path_buf()
        }
    }
}

impl ConfigStore for FileConfigStore {
    fn load(&self) -> Result<Config, PortError> {
        let (doc, _) = self.read()?;
        Ok(Config {
            has_projects_key: doc.contains_key(PROJECTS),
            projects: self.paths(&doc, PROJECTS)?,
            roots: self.paths(&doc, "roots")?,
            editor: self.app(&doc, "editor")?,
            terminal: self.app(&doc, "terminal")?,
        })
    }

    fn add_project(&self, path: &Path) -> Result<(), PortError> {
        let (mut doc, crlf) = self.read()?;
        if self.paths(&doc, PROJECTS)?.contains(&self.expand(path)) {
            return Ok(());
        }
        let path = path
            .to_str()
            .ok_or_else(|| self.invalid("project path is not UTF-8"))?;
        let item = doc
            .entry(PROJECTS)
            .or_insert(Item::Value(Value::Array(Array::new())));
        let array = item
            .as_array_mut()
            .ok_or_else(|| self.invalid("projects must be an array"))?;
        append(array, path);
        self.write(doc, crlf)
    }

    fn remove_project(&self, path: &Path) -> Result<(), PortError> {
        let (mut doc, crlf) = self.read()?;
        let path = self.expand(path);
        let matches: Vec<_> = self
            .paths(&doc, PROJECTS)?
            .iter()
            .enumerate()
            .filter_map(|(index, project)| (project == &path).then_some(index))
            .collect();
        if matches.is_empty() {
            return Ok(());
        }
        let array = doc
            .get_mut(PROJECTS)
            .and_then(Item::as_array_mut)
            .ok_or_else(|| self.invalid("projects must be an array"))?;
        for index in matches.into_iter().rev() {
            remove(array, index);
        }
        self.write(doc, crlf)
    }

    fn discover(&self, roots: &[PathBuf]) -> Result<Vec<PathBuf>, PortError> {
        let mut projects = Vec::new();
        for root in roots {
            let entries = match fs::read_dir(root) {
                Ok(entries) => entries,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            for entry in entries {
                let path = entry?.path();
                if path.join(".jj").is_dir() || path.join(".git").exists() {
                    projects.push(path);
                }
            }
        }
        projects.sort_by(|a, b| a.file_name().cmp(&b.file_name()).then_with(|| a.cmp(b)));
        Ok(projects)
    }
}

fn raw(text: Option<&RawString>) -> &str {
    text.and_then(RawString::as_str).unwrap_or_default()
}

fn append(array: &mut Array, path: &str) {
    let trailing = raw(Some(array.trailing()));
    let last = array.iter().last().map(|value| raw(value.decor().prefix()));
    let mut value = Value::from(path);
    if let Some((line, rest)) = trailing.split_once('\n') {
        let indent = last
            .and_then(|prefix| prefix.rsplit_once('\n'))
            .map(|(_, indent)| indent);
        let indent = indent.unwrap_or("  ");
        if line.contains('#') {
            value.decor_mut().set_prefix(format!("{line}\n{indent}"));
            array.set_trailing(format!("\n{rest}"));
        } else {
            value.decor_mut().set_prefix(format!("\n{indent}"));
        }
    } else if let Some(prefix) = last.filter(|prefix| !prefix.contains('#')) {
        let prefix = if prefix.is_empty() && array.len() == 1 {
            " "
        } else {
            prefix
        };
        value.decor_mut().set_prefix(prefix);
    }
    array.push_formatted(value);
}

fn remove(array: &mut Array, index: usize) {
    let value = array.remove(index);
    let prefix = raw(value.decor().prefix());
    let suffix = raw(value.decor().suffix());
    let comments = [prefix, suffix]
        .into_iter()
        .filter(|part| part.contains('#'))
        .map(|part| part.rsplit_once('\n').map_or(part, |(lines, _)| lines))
        .collect::<Vec<_>>()
        .join("\n");
    if comments.is_empty() {
        return;
    }
    let before = |remaining: &str| {
        let separator = if remaining
            .trim_start_matches([' ', '\t', '\r'])
            .starts_with('\n')
        {
            ""
        } else {
            "\n"
        };
        format!("{comments}{separator}{remaining}")
    };
    if let Some(next) = array.get_mut(index) {
        let prefix = before(raw(next.decor().prefix()));
        next.decor_mut().set_prefix(prefix);
    } else {
        array.set_trailing(before(raw(Some(array.trailing()))));
    }
}
