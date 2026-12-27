use std::ops::Range;
use std::sync::Arc;

use crate::app::diff_rows::{DiffRows, Row};
use crate::app::view::{CODE_TAB_WIDTH, display_line, test_indent};
use crate::domain::diff::{Diff, FileDiff, LineKind};
use crate::domain::names::Language;

use super::{AppState, Comparison, Effect, OpenWorkspace, Route, Tab, WorkspaceIdentity};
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
    /// The other list for the same name, in the same place.
    Show(NameAsk),
    Move(i32),
    Select(usize),
    Expand,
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
        path: RepoPath,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    identity: WorkspaceIdentity,
    comparison: Comparison,
    workspace: Workspace,
    range: DiffRange,
    changed: Vec<RepoPath>,
    pub request: u64,
    /// The first question asked from this place, the same while the list changes.
    pub opened: u64,
    pub anchor: Anchor,
    pub query: NameQuery,
    /// The name was asked from its own definition, so there is only its uses to show.
    pub at_definition: bool,
    pub heading: Option<NameHeading>,
    pub sites: Vec<NameSite>,
    /// How many of the sites define the name instead of using it.
    pub definitions: usize,
    pub selected: usize,
    pub searching: bool,
    pub capped: bool,
    pub file: Option<OpenedSite>,
    /// The selected site's file covers the diff.
    pub expanded: bool,
    pub notice: Option<&'static str>,
}

/// The line of the diff an answer sits under. A refresh can move it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    path: RepoPath,
    side: Side,
    line: u32,
    text: String,
    /// The lines before and after it, which tell it from others with its text.
    around: Around,
    /// No other line of the file reads the same.
    alone: bool,
    range: DiffRange,
}

type Around = (Option<String>, Option<String>);

impl Anchor {
    fn new(diff: &Diff, rows: &DiffRows, query: &NameQuery) -> Option<Self> {
        let file = file_index(diff, &query.path, query.side)?;
        let file = rows.file(diff, file)?;
        let text = lines_of(file, query.side)
            .find_map(|(number, text)| (number == query.line).then(|| text.to_owned()))?;
        let mut twins = lines_with(file, query.side, &text);
        let alone = twins.len() == 1;
        let at = twins.iter().position(|(number, _)| *number == query.line)?;
        let (_, around) = twins.swap_remove(at);
        Some(Self {
            path: query.path.clone(),
            side: query.side,
            line: query.line,
            text,
            around,
            alone,
            range: diff.range.clone(),
        })
    }

    fn row(&self, open: &OpenWorkspace) -> Option<usize> {
        let diff = open.displayed_diff()?;
        let file = file_index(diff, &self.path, self.side)?;
        open.rows.row_for_line(diff, file, self.side, self.line)
    }

    /// Follows the line to where a new version of the diff has it. When nothing
    /// tells it from another line that reads the same, it is gone.
    fn follow(&mut self, open: &OpenWorkspace) {
        let Some(diff) = open
            .displayed_diff()
            .filter(|diff| diff.range != self.range)
        else {
            return;
        };
        self.range = diff.range.clone();
        let twins = file_index(diff, &self.path, self.side)
            .and_then(|file| open.rows.file(diff, file))
            .map(|file| lines_with(file, self.side, &self.text))
            .unwrap_or_default();
        let mut same = twins
            .iter()
            .filter(|(_, around)| *around == self.around)
            .map(|(number, _)| *number);
        let found = match (same.next(), same.next(), twins.as_slice()) {
            (Some(number), None, _) => Some(number),
            (None, _, [(number, _)]) if self.alone => Some(*number),
            _ => None,
        };
        // No line has the number zero, so a line that is gone has no row either.
        self.line = found.unwrap_or(0);
    }
}

fn file_index(diff: &Diff, path: &RepoPath, side: Side) -> Option<usize> {
    diff.files.iter().position(|file| match side {
        Side::Old => file.old_path.as_ref().unwrap_or(&file.path) == path,
        Side::New => file.path == *path,
    })
}

fn lines_of(file: &FileDiff, side: Side) -> impl Iterator<Item = (u32, &str)> {
    file.hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter_map(move |line| {
            let number = match side {
                Side::Old => line.old_no,
                Side::New => line.new_no,
            }?;
            Some((number, line.text.as_str()))
        })
}

/// The lines that read as `text`, each with the ones around it.
fn lines_with(file: &FileDiff, side: Side, text: &str) -> Vec<(u32, Around)> {
    let mut found = Vec::new();
    let mut lines = lines_of(file, side).peekable();
    let mut before: Option<&str> = None;
    while let Some((number, line)) = lines.next() {
        if line == text {
            let after = lines.peek().map(|(_, next)| (*next).to_owned());
            found.push((number, (before.map(str::to_owned), after)));
        }
        before = Some(line);
    }
    found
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
    fn search(&self) -> Effect {
        Effect::Names(Box::new(Work::Search {
            request: self.request,
            workspace: self.workspace.clone(),
            range: self.range.clone(),
            changed: self.changed.clone(),
            query: self.query.clone(),
        }))
    }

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

    pub fn ask(&self) -> NameAsk {
        self.heading.map_or(self.query.ask, |heading| heading.ask)
    }

    fn receive(&mut self, events: Vec<NameEvent>) {
        for event in events {
            match event {
                NameEvent::Heading(heading) => {
                    self.heading = Some(heading);
                    self.at_definition |=
                        self.query.ask == NameAsk::Definition && heading.ask == NameAsk::Uses;
                }
                NameEvent::Sites(mut sites) => {
                    sites.truncate(MAX_NAME_SITES.saturating_sub(self.sites.len()));
                    self.definitions += sites.iter().filter(|site| site.defines).count();
                    self.at_definition |= self.heading.is_some_and(|heading| {
                        heading.ask == NameAsk::Uses && heading.side == self.query.side
                    }) && sites.iter().any(|site| {
                        site.defines
                            && site.line == self.query.line
                            && site.path == self.query.path
                            && name_columns(&self.anchor.text, site)
                                .any(|column| column == self.query.column as usize)
                    });
                    self.sites.append(&mut sites);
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
    let Some(mut reading) = state.names.take() else {
        return;
    };
    if reading.applies(state)
        && let Some(open) = &state.open
    {
        reading.anchor.follow(open);
        if reading.expanded || reading.anchor.row(open).is_some() {
            state.names = Some(reading);
            return;
        }
    }
    reading.stop(effects);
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
    let Some(anchor) = Anchor::new(diff, &open.rows, &query) else {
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
    let reading = Reading {
        identity,
        comparison,
        workspace,
        range,
        changed,
        request,
        opened: request,
        anchor,
        query,
        at_definition: false,
        heading: None,
        sites: Vec::new(),
        definitions: 0,
        selected: 0,
        searching: true,
        capped: false,
        file: None,
        expanded: false,
        notice: None,
    };
    effects.push(reading.search());
    state.names = Some(Box::new(reading));
    effects
}

fn show(state: &mut AppState, ask: NameAsk) -> Vec<Effect> {
    let Some(mut reading) = state.names.take_if(|reading| {
        reading.ask() != ask && !(reading.at_definition && ask == NameAsk::Definition)
    }) else {
        return Vec::new();
    };
    let mut effects = Vec::new();
    reading.stop(&mut effects);
    state.next_request += 1;
    reading.request = state.next_request;
    reading.query.ask = ask;
    reading.heading = None;
    reading.sites.clear();
    reading.definitions = 0;
    reading.selected = 0;
    reading.searching = true;
    reading.capped = false;
    reading.file = None;
    reading.notice = None;
    effects.push(reading.search());
    state.names = Some(reading);
    effects
}

fn select(state: &mut AppState, index: usize) -> Vec<Effect> {
    let Some(reading) = &mut state.names else {
        return Vec::new();
    };
    let Some(heading) = reading.heading else {
        return Vec::new();
    };
    let Some(site) = reading.sites.get(index).cloned() else {
        return Vec::new();
    };
    reading.selected = index;
    if reading.file.as_ref().is_some_and(|file| file.site == site) {
        return Vec::new();
    }
    let revision = match heading.side {
        Side::Old => reading.range.base.clone(),
        Side::New => reading.range.head.clone(),
    };
    let mut content = None;
    if let Some(mut file) = reading
        .file
        .take()
        .filter(|file| file.site.path == site.path)
    {
        match file.content.take() {
            None => {
                file.site = site;
                reading.file = Some(file);
                return Vec::new();
            }
            Some(Ok(read)) => content = Some(with_site(read, &site)),
            Some(Err(_)) => {}
        }
    }
    let known = content.is_some();
    let path = site.path.clone();
    state.next_request += 1;
    let request = state.next_request;
    reading.file = Some(OpenedSite {
        request,
        site,
        side: heading.side,
        revision,
        content,
    });
    if known {
        return Vec::new();
    }
    vec![Effect::Names(Box::new(Work::Open {
        request,
        workspace: reading.workspace.clone(),
        range: reading.range.clone(),
        side: heading.side,
        path,
    }))]
}

fn with_site(file: Arc<FileContent>, site: &NameSite) -> Result<Arc<FileContent>, String> {
    let holds = match file.as_ref() {
        FileContent::Text(text) => site
            .line
            .checked_sub(1)
            .and_then(|line| text.line(line as usize))
            .is_some_and(|line| has_site(line, site)),
        _ => true,
    };
    holds
        .then_some(file)
        .ok_or_else(|| "El nombre ya no está en esta línea".to_owned())
}

fn answer(
    state: &mut AppState,
    request: u64,
    events: Vec<NameEvent>,
    end: Option<Result<NameEnd, String>>,
) -> Vec<Effect> {
    let Some(reading) = state
        .names
        .as_mut()
        .filter(|reading| reading.request == request && reading.searching)
    else {
        return Vec::new();
    };
    reading.receive(events);
    if let Some(end) = end {
        reading.searching = false;
        reading.capped = matches!(end, Ok(NameEnd::Capped));
        reading.notice = match end {
            Err(_) => Some("No se pudo buscar el nombre"),
            Ok(NameEnd::Complete | NameEnd::Capped) if reading.sites.is_empty() => {
                Some(match reading.ask() {
                    NameAsk::Definition => "No se encontró la definición",
                    NameAsk::Uses => "No se encontraron usos",
                })
            }
            Ok(_) => None,
        };
    }
    if reading.file.is_none() {
        select(state, 0)
    } else {
        Vec::new()
    }
}

/// Where the diff has the selected site, as the path and line to reveal.
fn changed_site(state: &AppState) -> Option<(RepoPath, Side, u32)> {
    let file = state.names.as_ref()?.file.as_ref()?;
    let open = state.open.as_ref()?;
    // Only a whole diff can be scrolled to a line.
    let diff = open.diff.ready()?;
    let index = file_index(diff, &file.site.path, file.side)?;
    open.rows.file_for_path(diff.files[index].path.as_str())?;
    lines_of(open.rows.file(diff, index)?, file.side)
        .any(|(number, text)| number == file.site.line && has_site(text, &file.site))
        .then(|| (diff.files[index].path.clone(), file.side, file.site.line))
}

/// Leaves the answer for its selected site in the diff.
pub(super) fn go_to_site(state: &mut AppState) -> Vec<Effect> {
    let Some((path, side, line)) = changed_site(state) else {
        return Vec::new();
    };
    let mut effects = Vec::new();
    if let Some(mut reading) = state.names.take() {
        reading.stop(&mut effects);
    }
    effects.extend(super::reveal_line(state, path, side, line));
    effects
}

fn escape(state: &mut AppState) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(reading) = &mut state.names
        && std::mem::take(&mut reading.expanded)
    {
        reconcile(state, &mut effects);
    } else if let Some(mut reading) = state.names.take() {
        reading.stop(&mut effects);
    }
    effects
}

pub(super) fn update(state: &mut AppState, message: Message) -> Vec<Effect> {
    match message {
        Message::Ask { range, query } => ask(state, range, query),
        Message::Show(ask) => show(state, ask),
        Message::Answer {
            request,
            events,
            end,
        } => answer(state, request, events, end),
        Message::Move(delta) => {
            let Some(reading) = &state.names else {
                return Vec::new();
            };
            let index = reading
                .selected
                .saturating_add_signed(delta as isize)
                .min(reading.sites.len().saturating_sub(1));
            select(state, index)
        }
        Message::Select(index) => select(state, index),
        Message::Expand => {
            if let Some(reading) = &mut state.names {
                reading.expanded = reading.file.is_some();
            }
            Vec::new()
        }
        Message::Escape => escape(state),
        Message::File { request, result } => {
            if let Some(file) = state
                .names
                .as_mut()
                .and_then(|reading| reading.file.as_mut())
                .filter(|file| file.request == request)
            {
                file.content = Some(result.and_then(|read| with_site(read, &file.site)));
            }
            Vec::new()
        }
    }
}

impl AppState {
    pub fn name_reading(&self) -> Option<&Reading> {
        self.names.as_deref()
    }

    /// The row an answer sits under.
    pub fn name_row(&self) -> Option<usize> {
        self.names.as_ref()?.anchor.row(self.open.as_ref()?)
    }

    pub fn name_site_in_change(&self) -> bool {
        changed_site(self).is_some()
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
fn has_site(line: &str, site: &NameSite) -> bool {
    name_columns(line, site).next().is_some()
}

/// Where `line` has the name of `site`, whose text may be a part of a long line.
fn name_columns(line: &str, site: &NameSite) -> impl Iterator<Item = usize> {
    line.match_indices(site.text.trim_end())
        .map(|(at, _)| at + site.name.start as usize)
        .filter(|column| {
            line.get(..*column).is_some_and(|before| {
                !before
                    .chars()
                    .next_back()
                    .is_some_and(unicode_ident::is_xid_continue)
            })
        })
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
