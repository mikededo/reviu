use serde::Serialize;

use crate::domain::workspace::{DiffRange, RepoPath};

use super::state::{AppState, GuideLoad, Route, Tab, WorkspaceIdentity};
use super::view::{self, ComposerAnchor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    Workspace,
    Code,
    CodeTree,
    Guide,
    Files,
    FileTree,
    FileViewer,
}

impl Surface {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Code => "code",
            Self::CodeTree => "code_tree",
            Self::Guide => "guide",
            Self::Files => "files",
            Self::FileTree => "file_tree",
            Self::FileViewer => "file_viewer",
        }
    }

    pub fn applies(self, tab: Tab) -> bool {
        match self {
            Self::Workspace => true,
            Self::Code | Self::CodeTree => tab == Tab::Code,
            Self::Guide => tab == Tab::Guide,
            Self::Files | Self::FileTree | Self::FileViewer => tab == Tab::Files,
        }
    }
}

pub struct Binding {
    pub surface: Surface,
    pub action: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    key: &'static str,
    shift: bool,
    repeat: bool,
    command: bool,
}

const fn bare(
    surface: Surface,
    key: &'static str,
    action: &'static str,
    title: &'static str,
) -> Binding {
    Binding {
        surface,
        action,
        title,
        hint: key,
        key,
        shift: false,
        repeat: !matches!(surface, Surface::Guide | Surface::Workspace),
        command: false,
    }
}

const BINDINGS: &[Binding] = &[
    bare(Surface::Workspace, "1", "tab_code", "Ir a Cambios"),
    bare(Surface::Workspace, "2", "tab_guide", "Ir a Guía"),
    bare(Surface::Workspace, "3", "tab_files", "Ir a Código"),
    bare(
        Surface::Workspace,
        "w",
        "open_next_pending",
        "Abrir el siguiente workspace pendiente",
    ),
    bare(Surface::Code, "j", "next_file", "Archivo siguiente"),
    bare(Surface::Code, "k", "prev_file", "Archivo anterior"),
    bare(Surface::Code, "n", "next_change", "Cambio siguiente"),
    bare(Surface::Code, "p", "prev_change", "Cambio anterior"),
    Binding {
        repeat: false,
        ..bare(Surface::Code, "s", "point_name", "Señalar un nombre")
    },
    bare(
        Surface::Code,
        "v",
        "toggle_seen",
        "Alternar visto en el archivo actual",
    ),
    bare(
        Surface::Code,
        "u",
        "next_changed_file",
        "Siguiente archivo con cambios nuevos",
    ),
    bare(
        Surface::Code,
        "d",
        "toggle_layout",
        "Alternar vista dividida",
    ),
    Binding {
        hint: "⌘F",
        command: true,
        repeat: false,
        ..bare(Surface::Code, "f", "find", "Buscar en los cambios")
    },
    Binding {
        repeat: false,
        ..bare(
            Surface::Code,
            "c",
            "comment_line",
            "Comentar la línea actual",
        )
    },
    Binding {
        key: "j",
        hint: "⇧J",
        shift: true,
        ..bare(
            Surface::Code,
            "j",
            "grow_comment",
            "Ampliar el rango del comentario",
        )
    },
    Binding {
        key: "k",
        hint: "⇧K",
        shift: true,
        ..bare(
            Surface::Code,
            "k",
            "shrink_comment",
            "Reducir el rango del comentario",
        )
    },
    bare(
        Surface::CodeTree,
        "j",
        "next_tree_item",
        "Elemento siguiente del árbol de cambios",
    ),
    bare(
        Surface::CodeTree,
        "k",
        "prev_tree_item",
        "Elemento anterior del árbol de cambios",
    ),
    bare(
        Surface::CodeTree,
        "/",
        "focus_file_search",
        "Filtrar archivos de Cambios",
    ),
    bare(Surface::Guide, "j", "next_stop", "Parada siguiente"),
    bare(Surface::Guide, "k", "prev_stop", "Parada anterior"),
    bare(
        Surface::Guide,
        "n",
        "read_and_next",
        "Marcar como leída y continuar",
    ),
    Binding {
        hint: "⇧C",
        shift: true,
        ..bare(
            Surface::Workspace,
            "c",
            "toggle_comments",
            "Alternar panel de comentarios",
        )
    },
    bare(
        Surface::FileTree,
        "j",
        "next_tree_item",
        "Elemento siguiente del árbol de archivos",
    ),
    bare(
        Surface::FileTree,
        "k",
        "prev_tree_item",
        "Elemento anterior del árbol de archivos",
    ),
    bare(
        Surface::FileTree,
        "/",
        "focus_file_search",
        "Filtrar archivos",
    ),
    bare(
        Surface::FileViewer,
        "j",
        "next_line",
        "Bajar una línea en el archivo",
    ),
    bare(
        Surface::FileViewer,
        "k",
        "prev_line",
        "Subir una línea en el archivo",
    ),
    Binding {
        hint: "Espacio",
        ..bare(
            Surface::FileViewer,
            " ",
            "page_down",
            "Bajar una página en el archivo",
        )
    },
    Binding {
        hint: "⇧Espacio",
        shift: true,
        ..bare(
            Surface::FileViewer,
            " ",
            "page_up",
            "Subir una página en el archivo",
        )
    },
    Binding {
        repeat: false,
        ..bare(
            Surface::Files,
            "b",
            "blame_line",
            "Mostrar autor de la línea actual",
        )
    },
];

#[derive(Debug, Default)]
pub struct Key<'a> {
    pub key: &'a str,
    pub shift: bool,
    pub editing: bool,
    pub modified: bool,
    pub repeat: bool,
}

pub fn resolve(surface: Surface, key: Key<'_>) -> Option<&'static str> {
    if key.editing || key.modified {
        return None;
    }
    BINDINGS
        .iter()
        .find(|binding| {
            !binding.command
                && binding.surface == surface
                && (binding.shift == key.shift || binding.key == "/")
                && (binding.repeat || !key.repeat)
                && binding.key.eq_ignore_ascii_case(key.key)
        })
        .map(|binding| binding.action)
}

pub fn bindings(tab: Tab) -> impl Iterator<Item = &'static Binding> {
    BINDINGS
        .iter()
        .filter(move |binding| binding.surface.applies(tab))
}

pub fn hint(surface: Surface, action: &str) -> Option<&'static str> {
    BINDINGS
        .iter()
        .find(|binding| binding.surface == surface && binding.action == action)
        .map(|binding| binding.hint)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub surface: Surface,
    pub action: &'static str,
    scope: Scope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Scope {
    workspace: WorkspaceIdentity,
    tab: Tab,
    range: Option<DiffRange>,
    file: Option<RepoPath>,
    composer: Option<u64>,
}

impl Request {
    pub(super) fn issue(
        state: &AppState,
        id: u64,
        surface: Surface,
        action: &'static str,
    ) -> Option<Self> {
        let row = state.palette_diff_row;
        let scope = scope(state, surface, action, row)?;
        can_run(state, surface, action, row).then_some(Self {
            id,
            surface,
            action,
            scope,
        })
    }

    pub fn applies(&self, state: &AppState, row: usize) -> bool {
        scope(state, self.surface, self.action, row).as_ref() == Some(&self.scope)
            && can_run(state, self.surface, self.action, row)
    }
}

fn scope(state: &AppState, surface: Surface, action: &str, row: usize) -> Option<Scope> {
    let Route::Workspace { name, tab } = &state.route else {
        return None;
    };
    if !surface.applies(*tab) {
        return None;
    }
    let open = state.open.as_ref().filter(|open| open.name == *name)?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)?;
    let diff = open.displayed_diff();
    let mut composer = None;
    let file = match surface {
        Surface::Files | Surface::FileViewer => state.file_browser()?.active.clone(),
        Surface::Code if matches!(action, "grow_comment" | "shrink_comment") => {
            composer = open.composer_session;
            Some(open.composer_lines.as_ref()?.path.clone())
        }
        Surface::Code => open
            .rows
            .file_at(row)
            .and_then(|index| diff?.files.get(index))
            .map(|file| file.path.clone()),
        _ => None,
    };
    Some(Scope {
        workspace: WorkspaceIdentity::new(&state.repo.ready()?.root, &entry.workspace),
        tab: *tab,
        range: diff.map(|diff| diff.range.clone()),
        file,
        composer,
    })
}

pub(super) fn available(state: &AppState, surface: Surface, action: &str) -> bool {
    can_run(state, surface, action, state.palette_diff_row)
}

fn can_run(state: &AppState, surface: Surface, action: &str, row: usize) -> bool {
    let Route::Workspace { name, tab } = &state.route else {
        return false;
    };
    if !surface.applies(*tab) {
        return false;
    }
    let Some(open) = state.open.as_ref().filter(|open| open.name == *name) else {
        return false;
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)
    else {
        return false;
    };
    if state.repo.ready().is_none() {
        return false;
    }
    let editable = entry.review_error.is_none();
    match surface {
        Surface::Workspace => true,
        Surface::Guide => {
            let GuideLoad::Ready(resolved) = &open.guide_load else {
                return false;
            };
            let stops = super::state::guide::rail_ids(resolved);
            let current = stops
                .iter()
                .position(|id| id == &open.guide_stop)
                .unwrap_or(0);
            match action {
                "prev_stop" => current > 0,
                "next_stop" => current + 1 < stops.len(),
                "read_and_next" => stops.get(current).is_some_and(|id| {
                    id == &open.guide_stop
                        && (current + 1 < stops.len()
                            || (editable
                                && resolved.fingerprints.get(id).is_some_and(|&fingerprint| {
                                    !entry.review.is_stop_read(id, fingerprint)
                                })))
                }),
                _ => false,
            }
        }
        Surface::FileTree => state
            .file_browser()
            .is_some_and(|browser| action == "focus_file_search" || !browser.rows.is_empty()),
        Surface::Files | Surface::FileViewer => state
            .file_browser()
            .and_then(|browser| browser.active_file())
            .is_some_and(|file| file.has_text_pane()),
        Surface::Code | Surface::CodeTree => {
            let Some(diff) = open
                .displayed_diff()
                .filter(|diff| !diff.files.is_empty() && !open.rows.rows.is_empty())
            else {
                return false;
            };
            match action {
                "focus_file_search" | "toggle_layout" | "point_name" | "find" => true,
                "next_tree_item" | "prev_tree_item" => !open.tree.is_empty(),
                "next_file" => open
                    .rows
                    .file_at(row)
                    .and_then(|file| open.rows.next_file(file))
                    .is_some(),
                "prev_file" => open
                    .rows
                    .file_at(row)
                    .and_then(|file| open.rows.prev_file(file))
                    .is_some(),
                "next_change" => open.rows.next_change(diff, row).is_some(),
                "prev_change" => open.rows.prev_change(diff, row).is_some(),
                "toggle_seen" => {
                    editable && open.diff.ready().is_some() && open.rows.file_at(row).is_some()
                }
                "next_changed_file" => super::state::has_changed_since_seen(state),
                "comment_line" => {
                    editable
                        && open.composer_session.is_none()
                        && view::comment_target_at_cursor(state, row).is_some()
                }
                "grow_comment" | "shrink_comment" => {
                    editable && resize_end(state, action == "grow_comment").is_some()
                }
                _ => false,
            }
        }
    }
}

fn resize_end(state: &AppState, grow: bool) -> Option<u32> {
    let open = state.open.as_ref()?;
    let lines = open.composer_lines.as_ref()?;
    let start = ComposerAnchor {
        workspace: &open.name,
        base: Some(lines.range.base.as_str()),
        head: Some(lines.range.head.as_str()),
        path: lines.path.as_str(),
        side: lines.side,
        line: *lines.lines.start(),
        outdated: false,
        draft_id: None,
    };
    view::resize_comment_range(state, start, *lines.lines.end(), grow)
}
