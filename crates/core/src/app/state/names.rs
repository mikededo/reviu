use std::ops::Range;
use std::sync::Arc;

use crate::app::diff_rows::Row;
use crate::app::view::{CODE_TAB_WIDTH, display_line, test_indent};
use crate::domain::diff::LineKind;
use crate::domain::names::Language;

use super::{AppState, Comparison, Effect, Route, Tab, WorkspaceIdentity};
use crate::domain::files::FileContent;
use crate::domain::names::{
    Certainty, MAX_NAME_SITES, NameAsk, NameEnd, NameEvent, NameHeading, NameQuery, NameSite,
};
use crate::domain::review::Side;
use crate::domain::workspace::{CommitId, DiffRange, RepoPath, Workspace};

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Ask {
        range: DiffRange,
        query: NameQuery,
    },
    Answer {
        request: u64,
        events: Vec<NameEvent>,
        end: Option<Result<NameEnd, String>>,
    },
    Move(i32),
    Open(usize),
    Escape,
    File {
        request: u64,
        result: Result<Arc<FileContent>, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    Search {
        request: u64,
        workspace: Workspace,
        range: DiffRange,
        changed: Vec<RepoPath>,
        query: NameQuery,
    },
    Stop(u64),
    Open {
        request: u64,
        workspace: Workspace,
        range: DiffRange,
        side: Side,
        site: NameSite,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    identity: WorkspaceIdentity,
    comparison: Comparison,
    workspace: Workspace,
    range: DiffRange,
    pub request: u64,
    pub query: NameQuery,
    pub heading: Option<NameHeading>,
    pub sites: Vec<NameSite>,
    pub selected: usize,
    pub searching: bool,
    pub capped: bool,
    pub panel: bool,
    pub file: Option<OpenedSite>,
    pub notice: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenedSite {
    pub request: u64,
    pub site: NameSite,
    pub side: Side,
    pub revision: CommitId,
    pub content: Option<Result<Arc<FileContent>, String>>,
}

impl Reading {
    fn stop(&mut self, effects: &mut Vec<Effect>) {
        if std::mem::take(&mut self.searching) {
            effects.push(Effect::Names(Box::new(Work::Stop(self.request))));
        }
    }

    fn applies(&self, state: &AppState) -> bool {
        let Some((identity, _)) = workspace(state) else {
            return false;
        };
        let Some(open) = &state.open else {
            return false;
        };
        identity == self.identity
            && open.comparison == self.comparison
            && open.pending_comparison.is_none()
    }

    fn receive(&mut self, events: Vec<NameEvent>) {
        for event in events {
            match event {
                NameEvent::Heading(heading) => {
                    self.heading = Some(heading);
                    self.panel = heading.ask == NameAsk::Uses;
                }
                NameEvent::Sites(mut sites) => {
                    sites.truncate(MAX_NAME_SITES.saturating_sub(self.sites.len()));
                    self.sites.append(&mut sites);
                    if self.sites.len() > 1 {
                        self.panel = true;
                    }
                }
            }
        }
    }
}

fn workspace(state: &AppState) -> Option<(WorkspaceIdentity, &Workspace)> {
    let Route::Workspace {
        name,
        tab: Tab::Code,
    } = &state.route
    else {
        return None;
    };
    let repo = state.repo.ready()?;
    let workspace = &state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?
        .workspace;
    Some((WorkspaceIdentity::new(&repo.root, workspace), workspace))
}

pub(super) fn reconcile(state: &mut AppState, effects: &mut Vec<Effect>) {
    if state
        .names
        .as_ref()
        .is_some_and(|reading| !reading.applies(state))
        && let Some(mut reading) = state.names.take()
    {
        reading.stop(effects);
    }
}

fn ask(state: &mut AppState, range: DiffRange, query: NameQuery) -> Vec<Effect> {
    let Some((identity, workspace)) = workspace(state) else {
        return Vec::new();
    };
    let Some(open) = state
        .open
        .as_ref()
        .filter(|open| open.pending_comparison.is_none())
    else {
        return Vec::new();
    };
    let Some(diff) = open.displayed_diff().filter(|diff| diff.range == range) else {
        return Vec::new();
    };
    let workspace = workspace.clone();
    let comparison = open.comparison.clone();
    let changed = diff
        .files
        .iter()
        .flat_map(|file| std::iter::once(file.path.clone()).chain(file.old_path.clone()))
        .collect();
    state.next_request += 1;
    let request = state.next_request;
    let mut effects = Vec::new();
    if let Some(mut reading) = state.names.take() {
        reading.stop(&mut effects);
    }
    effects.push(Effect::Names(Box::new(Work::Search {
        request,
        workspace: workspace.clone(),
        range: range.clone(),
        changed,
        query: query.clone(),
    })));
    state.names = Some(Box::new(Reading {
        identity,
        comparison,
        workspace,
        range,
        request,
        query,
        heading: None,
        sites: Vec::new(),
        selected: 0,
        searching: true,
        capped: false,
        panel: false,
        file: None,
        notice: None,
    }));
    effects
}

fn open_site(state: &mut AppState, index: usize) -> Vec<Effect> {
    let Some(reading) = &mut state.names else {
        return Vec::new();
    };
    let Some(heading) = reading.heading else {
        return Vec::new();
    };
    let Some(site) = reading.sites.get(index).cloned() else {
        return Vec::new();
    };
    let revision = match heading.side {
        Side::Old => reading.range.base.clone(),
        Side::New => reading.range.head.clone(),
    };
    state.next_request += 1;
    let request = state.next_request;
    reading.selected = index;
    reading.file = Some(OpenedSite {
        request,
        site: site.clone(),
        side: heading.side,
        revision,
        content: None,
    });
    vec![Effect::Names(Box::new(Work::Open {
        request,
        workspace: reading.workspace.clone(),
        range: reading.range.clone(),
        side: heading.side,
        site,
    }))]
}

pub(super) fn update(state: &mut AppState, message: Message) -> Vec<Effect> {
    if let Message::Ask { range, query } = message {
        return ask(state, range, query);
    }
    let Some(reading) = &mut state.names else {
        return Vec::new();
    };
    match message {
        Message::Ask { .. } => unreachable!(),
        Message::Answer {
            request,
            events,
            end,
        } => {
            if reading.request != request || !reading.searching {
                return Vec::new();
            }
            reading.receive(events);
            let Some(end) = end else { return Vec::new() };
            reading.searching = false;
            match end {
                Err(_) => reading.notice = Some("No se pudo buscar el nombre"),
                Ok(NameEnd::Stopped) => return Vec::new(),
                Ok(end) => {
                    reading.capped = end == NameEnd::Capped;
                    if reading.sites.is_empty() {
                        reading.notice = Some(
                            match reading
                                .heading
                                .map_or(reading.query.ask, |heading| heading.ask)
                            {
                                NameAsk::Definition => "No se encontró la definición",
                                NameAsk::Uses => "No se encontraron usos",
                            },
                        );
                        reading.panel = false;
                    } else if !reading.panel {
                        return open_site(state, 0);
                    }
                }
            }
        }
        Message::Move(delta) => {
            reading.selected = reading
                .selected
                .saturating_add_signed(delta as isize)
                .min(reading.sites.len().saturating_sub(1));
        }
        Message::Open(index) => return open_site(state, index),
        Message::Escape => {
            let mut effects = Vec::new();
            reading.stop(&mut effects);
            if reading.file.take().is_none() || !reading.panel {
                state.names = None;
            }
            return effects;
        }
        Message::File { request, result } => {
            if let Some(file) = &mut reading.file
                && file.request == request
            {
                file.content = Some(result);
            }
        }
    }
    Vec::new()
}

impl AppState {
    pub fn name_reading(&self) -> Option<&Reading> {
        self.names.as_deref()
    }

    pub fn name_range(&self) -> Option<&DiffRange> {
        self.open.as_ref()?.displayed_diff().map(|diff| &diff.range)
    }

    pub fn awaits_name_reply(&self, message: &Message) -> bool {
        match message {
            Message::Answer { request, .. } => self
                .name_reading()
                .is_some_and(|reading| reading.request == *request && reading.searching),
            Message::File { request, .. } => self
                .name_reading()
                .and_then(|reading| reading.file.as_ref())
                .is_some_and(|file| file.request == *request && file.content.is_none()),
            _ => true,
        }
    }
}

/// Whether `line` still reads as it did when `site` was found.
pub fn has_site(line: &str, site: &NameSite) -> bool {
    line.contains(site.text.trim_end())
}

pub struct CodeLine<'a> {
    pub path: &'a RepoPath,
    pub side: Side,
    pub number: u32,
    pub source: &'a str,
    pub display: String,
    stripped: usize,
}

pub fn code_line(state: &AppState, row: Row, side: Option<Side>) -> Option<CodeLine<'_>> {
    if !matches!(state.route, Route::Workspace { tab: Tab::Code, .. }) {
        return None;
    }
    let open = state.open.as_ref()?;
    let diff = open.displayed_diff()?;
    let (file, hunk, line) = match row {
        Row::Line { file, hunk, line } if side.is_none() => (file, hunk, line),
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => (
            file,
            hunk,
            match side? {
                Side::Old => left?,
                Side::New => right?,
            },
        ),
        _ => return None,
    };
    let patch = open.rows.file(diff, file)?;
    let line = patch.hunks.get(hunk)?.lines.get(line)?;
    let side = side.unwrap_or(if line.kind == LineKind::Removed {
        Side::Old
    } else {
        Side::New
    });
    let (path, number) = match side {
        Side::Old => (patch.old_path.as_ref().unwrap_or(&patch.path), line.old_no?),
        Side::New => (&patch.path, line.new_no?),
    };
    Language::of(path.as_str())?;
    let (display, offset, _) = display_line(line, test_indent(state, file, hunk, side));
    Some(CodeLine {
        path,
        side,
        number,
        source: line.text.as_str(),
        display: expand_tabs(&display),
        stripped: offset.stripped(),
    })
}

pub struct PointedName {
    pub query: NameQuery,
    pub painted: Range<usize>,
}

impl CodeLine<'_> {
    pub fn names(&self, excluded: &[Range<usize>]) -> Vec<PointedName> {
        let language = Language::of(self.path.as_str());
        let dollar = matches!(
            language,
            Some(Language::TypeScript | Language::Tsx | Language::JavaScript | Language::Svelte)
        );
        let mut words = Vec::new();
        let mut start = None;
        let mut painted = 0;
        let mut column = 0;
        for (byte, ch) in self
            .source
            .char_indices()
            .chain(std::iter::once((self.source.len(), '\0')))
        {
            let continues = unicode_ident::is_xid_continue(ch) || (dollar && ch == '$');
            if continues {
                let begins = unicode_ident::is_xid_start(ch) || ch == '_' || (dollar && ch == '$');
                start.get_or_insert((byte, painted, begins));
            } else if let Some((from, at, begins)) = start.take()
                && begins
                && at >= self.stripped
                && &self.source[from..byte] != "_"
                && !excluded
                    .iter()
                    .any(|span| span.start < painted && at < span.end)
                && let Ok(column) = u32::try_from(from)
            {
                words.push(PointedName {
                    query: NameQuery {
                        name: self.source[from..byte].to_owned(),
                        ask: NameAsk::Definition,
                        side: self.side,
                        path: self.path.clone(),
                        line: self.number,
                        column,
                    },
                    painted: at - self.stripped..painted - self.stripped,
                });
            }
            let width = if ch == '\t' {
                CODE_TAB_WIDTH - column % CODE_TAB_WIDTH
            } else {
                1
            };
            column += width;
            painted += if ch == '\t' { width } else { ch.len_utf8() };
        }
        words
    }
}

fn expand_tabs(text: &str) -> String {
    let mut expanded = String::new();
    let mut column = 0;
    for ch in text.chars() {
        if ch == '\t' {
            let width = CODE_TAB_WIDTH - column % CODE_TAB_WIDTH;
            expanded.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            expanded.push(ch);
            column += 1;
        }
    }
    expanded
}

pub fn match_warning(heading: NameHeading) -> Option<&'static str> {
    match (heading.certainty, heading.ask) {
        (Certainty::Exact, _) => None,
        (Certainty::ByName, NameAsk::Definition) => Some("Coincide solo el nombre"),
        (Certainty::ByName, NameAsk::Uses) => {
            Some("Por nombre: puede incluir otros con el mismo nombre")
        }
    }
}

#[cfg(test)]
mod tests;
