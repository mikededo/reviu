use serde::Serialize;

use super::state::Tab;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    Workspace,
    Code,
    Guide,
    FileTree,
    FileViewer,
}

impl Surface {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Code => "code",
            Self::Guide => "guide",
            Self::FileTree => "file_tree",
            Self::FileViewer => "file_viewer",
        }
    }

    pub fn applies(self, tab: Tab) -> bool {
        match self {
            Self::Workspace => true,
            Self::Code => tab == Tab::Code,
            Self::Guide => tab == Tab::Guide,
            Self::FileTree | Self::FileViewer => tab == Tab::Files,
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
    }
}

const BINDINGS: &[Binding] = &[
    bare(Surface::Workspace, "1", "tab_code", "Ir a Cambios"),
    bare(Surface::Workspace, "2", "tab_guide", "Ir a Guía"),
    bare(Surface::Workspace, "3", "tab_files", "Ir a Código"),
    bare(Surface::Code, "j", "next_file", "Archivo siguiente"),
    bare(Surface::Code, "k", "prev_file", "Archivo anterior"),
    bare(Surface::Code, "n", "next_change", "Cambio siguiente"),
    bare(Surface::Code, "p", "prev_change", "Cambio anterior"),
    bare(
        Surface::Code,
        "v",
        "toggle_seen",
        "Alternar visto en el archivo actual",
    ),
    bare(
        Surface::Code,
        "d",
        "toggle_layout",
        "Alternar vista dividida",
    ),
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
        "Buscar en el árbol de archivos",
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
            Surface::FileViewer,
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
            binding.surface == surface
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
}
