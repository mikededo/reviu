use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::settings::PaneWidths;

mod included;

pub use included::{IncludedTheme, included_themes};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    Dark,
    Light,
}

impl Appearance {
    pub fn id(self) -> &'static str {
        match self {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
        }
    }

    pub fn base_name(self) -> &'static str {
        match self {
            Appearance::Dark => "Zeron Dark",
            Appearance::Light => "GitHub Light",
        }
    }

    /// The included theme this appearance wears until the reader picks one.
    pub fn default_theme(self) -> ThemeId {
        ThemeId::new(match self {
            Appearance::Dark => "reviu-dark",
            Appearance::Light => "reviu-light",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ThemeId(String);

impl ThemeId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ThemeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomTheme {
    pub id: ThemeId,
    pub name: String,
    pub base: Appearance,
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TokenKind {
    Color,
    Number { min: f32, max: f32, step: f32 },
    Font,
    Shadow,
    Choice(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenGroup {
    Surfaces,
    Text,
    Lines,
    Accent,
    Changes,
    Guide,
    Comments,
    Syntax,
    Icons,
    Typography,
    Spacing,
    Sizes,
    Radii,
    Effects,
    Motion,
}

impl TokenGroup {
    pub const ALL: [TokenGroup; 15] = [
        TokenGroup::Surfaces,
        TokenGroup::Text,
        TokenGroup::Lines,
        TokenGroup::Accent,
        TokenGroup::Changes,
        TokenGroup::Guide,
        TokenGroup::Comments,
        TokenGroup::Syntax,
        TokenGroup::Icons,
        TokenGroup::Typography,
        TokenGroup::Spacing,
        TokenGroup::Sizes,
        TokenGroup::Radii,
        TokenGroup::Effects,
        TokenGroup::Motion,
    ];

    pub fn id(self) -> &'static str {
        match self {
            TokenGroup::Surfaces => "surfaces",
            TokenGroup::Text => "text",
            TokenGroup::Lines => "lines",
            TokenGroup::Accent => "accent",
            TokenGroup::Changes => "changes",
            TokenGroup::Guide => "guide",
            TokenGroup::Comments => "comments",
            TokenGroup::Syntax => "syntax",
            TokenGroup::Icons => "icons",
            TokenGroup::Typography => "typography",
            TokenGroup::Spacing => "spacing",
            TokenGroup::Sizes => "sizes",
            TokenGroup::Radii => "radii",
            TokenGroup::Effects => "effects",
            TokenGroup::Motion => "motion",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            TokenGroup::Surfaces => "Superficies",
            TokenGroup::Text => "Texto",
            TokenGroup::Lines => "Líneas",
            TokenGroup::Accent => "Acento",
            TokenGroup::Changes => "Cambios",
            TokenGroup::Guide => "Guía",
            TokenGroup::Comments => "Comentarios",
            TokenGroup::Syntax => "Sintaxis",
            TokenGroup::Icons => "Iconos",
            TokenGroup::Typography => "Tipografía",
            TokenGroup::Spacing => "Espaciado",
            TokenGroup::Sizes => "Tamaños",
            TokenGroup::Radii => "Radios",
            TokenGroup::Effects => "Efectos",
            TokenGroup::Motion => "Movimiento",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TokenSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub group: TokenGroup,
    pub kind: TokenKind,
}

const EASINGS: &[&str] = &[
    "linear",
    "out(2)",
    "out(3)",
    "inOut(2)",
    "inOut(3)",
    "cubicBezier(0.25, 0.1, 0.25, 1)",
];

const FONT_SIZE_MIN: f32 = 8.0;
const FONT_SIZE_MAX: f32 = 32.0;
const LINE_HEIGHT_MIN: f32 = 10.0;
const LINE_HEIGHT_MAX: f32 = 48.0;
const WEIGHT_MIN: f32 = 100.0;
const WEIGHT_MAX: f32 = 900.0;
const SPACE_MIN: f32 = 0.0;
const SPACE_MAX: f32 = 64.0;
const SIDEBAR_MIN: f32 = PaneWidths::SIDEBAR.min as f32;
const SIDEBAR_MAX: f32 = PaneWidths::SIDEBAR.max as f32;
const FILES_MIN: f32 = PaneWidths::FILES.min as f32;
const FILES_MAX: f32 = PaneWidths::FILES.max as f32;
const PANEL_MIN: f32 = 320.0;
const PANEL_MAX: f32 = 720.0;
const GUTTER_MIN: f32 = 24.0;
const GUTTER_MAX: f32 = 72.0;
const SIGN_MIN: f32 = 8.0;
const SIGN_MAX: f32 = 32.0;
const ROW_MIN: f32 = 20.0;
const ROW_MAX: f32 = 56.0;
const CONTENT_INSET_MIN: f32 = 0.0;
const CONTENT_INSET_MAX: f32 = 40.0;
const RADIUS_MIN: f32 = 0.0;
const RADIUS_MAX: f32 = 32.0;
const FULL_RADIUS_MAX: f32 = 999.0;
const DURATION_MIN: f32 = 0.0;
const DURATION_MAX: f32 = 1000.0;

const fn number(min: f32, max: f32, step: f32) -> TokenKind {
    TokenKind::Number { min, max, step }
}

const fn color() -> TokenKind {
    TokenKind::Color
}

const fn font() -> TokenKind {
    TokenKind::Font
}

const fn shadow() -> TokenKind {
    TokenKind::Shadow
}

const fn choice() -> TokenKind {
    TokenKind::Choice(EASINGS)
}

static CATALOG: [TokenSpec; 132] = [
    TokenSpec {
        name: "reviu.window",
        label: "Fondo de ventana",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.sidebar",
        label: "Fondo de barra lateral",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.surface",
        label: "Superficie base",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.raised",
        label: "Superficie elevada",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.inset",
        label: "Superficie hundida",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.menu",
        label: "Fondo de menú",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.tooltip.bg",
        label: "Fondo de globo",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.tooltip.text",
        label: "Texto de globo",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hunk",
        label: "Fondo de bloque",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hover",
        label: "Fondo al pasar",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.active",
        label: "Fondo pulsado",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.selected",
        label: "Fondo seleccionado",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.scroll",
        label: "Pulgar de desplazamiento",
        group: TokenGroup::Surfaces,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.text.primary",
        label: "Texto principal",
        group: TokenGroup::Text,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.text.secondary",
        label: "Texto secundario",
        group: TokenGroup::Text,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.text.tertiary",
        label: "Texto terciario",
        group: TokenGroup::Text,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.text.disabled",
        label: "Texto deshabilitado",
        group: TokenGroup::Text,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.line",
        label: "Borde",
        group: TokenGroup::Lines,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.line.strong",
        label: "Borde marcado",
        group: TokenGroup::Lines,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.accent",
        label: "Acento base",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.accent.hover",
        label: "Acento al pasar",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.accent.strong",
        label: "Acento fuerte",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.accent.ink",
        label: "Tinta de acento",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.accent.soft",
        label: "Acento suave",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.accent.line",
        label: "Línea de acento",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.accent.on",
        label: "Texto sobre acento",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.primary.bg",
        label: "Fondo principal",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.primary.hover",
        label: "Fondo principal al pasar",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.primary.text",
        label: "Texto de acción principal",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.selection",
        label: "Fondo de selección",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.selection.inactive",
        label: "Fondo de selección en segundo plano",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.ring",
        label: "Anillo de foco",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.match",
        label: "Fondo de coincidencia",
        group: TokenGroup::Accent,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.add",
        label: "Adición",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.add.bg",
        label: "Fondo de adición",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.add.gut",
        label: "Margen de adición",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.add.line",
        label: "Línea de adición",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.del",
        label: "Eliminación",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.del.bg",
        label: "Fondo de eliminación",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.del.gut",
        label: "Margen de eliminación",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.del.line",
        label: "Línea de eliminación",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.warn",
        label: "Aviso",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.warn.bg",
        label: "Fondo de aviso",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.warn.line",
        label: "Línea de aviso",
        group: TokenGroup::Changes,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.guide",
        label: "Guía",
        group: TokenGroup::Guide,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.guide.text",
        label: "Texto de guía",
        group: TokenGroup::Guide,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.guide.bg",
        label: "Fondo de guía",
        group: TokenGroup::Guide,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.guide.line",
        label: "Línea de guía",
        group: TokenGroup::Guide,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.mine",
        label: "Comentario",
        group: TokenGroup::Comments,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.mine.text",
        label: "Texto de comentario",
        group: TokenGroup::Comments,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.mine.bg",
        label: "Fondo de comentario",
        group: TokenGroup::Comments,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.mine.line",
        label: "Línea de comentario",
        group: TokenGroup::Comments,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.mine.on",
        label: "Texto sobre comentario",
        group: TokenGroup::Comments,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.text",
        label: "Texto de código",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.keyword",
        label: "Palabra clave",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.string",
        label: "Cadena",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.type",
        label: "Tipo",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.function",
        label: "Función",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.number",
        label: "Número",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.comment",
        label: "Comentario de código",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.tag",
        label: "Etiqueta",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.attribute",
        label: "Atributo",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.syntax.property",
        label: "Propiedad",
        group: TokenGroup::Syntax,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.blue",
        label: "Icono azul",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.cyan",
        label: "Icono cian",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.yellow",
        label: "Icono amarillo",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.violet",
        label: "Icono violeta",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.red",
        label: "Icono rojo",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.green",
        label: "Icono verde",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.orange",
        label: "Icono naranja",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "reviu.hue.gray",
        label: "Icono gris",
        group: TokenGroup::Icons,
        kind: color(),
    },
    TokenSpec {
        name: "font.sans",
        label: "Fuente de interfaz",
        group: TokenGroup::Typography,
        kind: font(),
    },
    TokenSpec {
        name: "font.mono",
        label: "Fuente de código",
        group: TokenGroup::Typography,
        kind: font(),
    },
    TokenSpec {
        name: "reviu.font.size.10",
        label: "Texto mínimo",
        group: TokenGroup::Typography,
        kind: number(FONT_SIZE_MIN, FONT_SIZE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.font.size.11",
        label: "Texto auxiliar",
        group: TokenGroup::Typography,
        kind: number(FONT_SIZE_MIN, FONT_SIZE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.font.size.12",
        label: "Texto de cuerpo",
        group: TokenGroup::Typography,
        kind: number(FONT_SIZE_MIN, FONT_SIZE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.font.size.13",
        label: "Texto estándar",
        group: TokenGroup::Typography,
        kind: number(FONT_SIZE_MIN, FONT_SIZE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.font.size.14",
        label: "Texto destacado",
        group: TokenGroup::Typography,
        kind: number(FONT_SIZE_MIN, FONT_SIZE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.font.size.15",
        label: "Texto de títulos",
        group: TokenGroup::Typography,
        kind: number(FONT_SIZE_MIN, FONT_SIZE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.font.size.20",
        label: "Título grande",
        group: TokenGroup::Typography,
        kind: number(FONT_SIZE_MIN, FONT_SIZE_MAX, 1.0),
    },
    TokenSpec {
        name: "font.line.xs",
        label: "Interlineado mínimo",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "font.line.sm",
        label: "Interlineado pequeño",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "font.line.lg",
        label: "Interlineado grande",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "font.line.xl",
        label: "Interlineado extra grande",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "font.line.xxl",
        label: "Interlineado doble grande",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "reviu.font.line.ui",
        label: "Interlineado de interfaz",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "reviu.font.line.doc",
        label: "Interlineado de documento",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "reviu.font.line.code",
        label: "Interlineado de código",
        group: TokenGroup::Typography,
        kind: number(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1),
    },
    TokenSpec {
        name: "font.weight.light",
        label: "Grosor ligero",
        group: TokenGroup::Typography,
        kind: number(WEIGHT_MIN, WEIGHT_MAX, 100.0),
    },
    TokenSpec {
        name: "font.weight.regular",
        label: "Grosor normal",
        group: TokenGroup::Typography,
        kind: number(WEIGHT_MIN, WEIGHT_MAX, 100.0),
    },
    TokenSpec {
        name: "font.weight.medium",
        label: "Grosor medio",
        group: TokenGroup::Typography,
        kind: number(WEIGHT_MIN, WEIGHT_MAX, 100.0),
    },
    TokenSpec {
        name: "font.weight.semibold",
        label: "Grosor seminegrita",
        group: TokenGroup::Typography,
        kind: number(WEIGHT_MIN, WEIGHT_MAX, 100.0),
    },
    TokenSpec {
        name: "reviu.space.1",
        label: "Separación mínima",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.2",
        label: "Separación muy pequeña",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.3",
        label: "Separación pequeña",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.4",
        label: "Separación base",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.compact",
        label: "Separación compacta",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.5",
        label: "Separación media",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.6",
        label: "Separación amplia",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.7",
        label: "Separación grande",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.8",
        label: "Separación extra grande",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.9",
        label: "Separación de sección",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.space.10",
        label: "Separación de página",
        group: TokenGroup::Spacing,
        kind: number(SPACE_MIN, SPACE_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.sidebar",
        label: "Ancho de barra lateral",
        group: TokenGroup::Sizes,
        kind: number(SIDEBAR_MIN, SIDEBAR_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.sidebarCompact",
        label: "Barra lateral compacta",
        group: TokenGroup::Sizes,
        kind: number(SIDEBAR_MIN, SIDEBAR_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.filesCompact",
        label: "Árbol compacto",
        group: TokenGroup::Sizes,
        kind: number(FILES_MIN, FILES_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.files",
        label: "Ancho de archivos",
        group: TokenGroup::Sizes,
        kind: number(FILES_MIN, FILES_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.panel",
        label: "Ancho del panel",
        group: TokenGroup::Sizes,
        kind: number(PANEL_MIN, PANEL_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.gutter",
        label: "Canal de números",
        group: TokenGroup::Sizes,
        kind: number(GUTTER_MIN, GUTTER_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.sign",
        label: "Ancho de signos",
        group: TokenGroup::Sizes,
        kind: number(SIGN_MIN, SIGN_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.contentInset",
        label: "Margen interior",
        group: TokenGroup::Sizes,
        kind: number(CONTENT_INSET_MIN, CONTENT_INSET_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.row",
        label: "Altura de fila",
        group: TokenGroup::Sizes,
        kind: number(ROW_MIN, ROW_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.sidebarRow",
        label: "Fila de barra lateral",
        group: TokenGroup::Sizes,
        kind: number(ROW_MIN, ROW_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.control",
        label: "Altura de control",
        group: TokenGroup::Sizes,
        kind: number(ROW_MIN, ROW_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.size.bar",
        label: "Altura de barra",
        group: TokenGroup::Sizes,
        kind: number(ROW_MIN, ROW_MAX, 1.0),
    },
    TokenSpec {
        name: "radius.sm",
        label: "Radio pequeño",
        group: TokenGroup::Radii,
        kind: number(RADIUS_MIN, RADIUS_MAX, 1.0),
    },
    TokenSpec {
        name: "radius.md",
        label: "Radio medio",
        group: TokenGroup::Radii,
        kind: number(RADIUS_MIN, RADIUS_MAX, 1.0),
    },
    TokenSpec {
        name: "radius.lg",
        label: "Radio grande",
        group: TokenGroup::Radii,
        kind: number(RADIUS_MIN, RADIUS_MAX, 1.0),
    },
    TokenSpec {
        name: "radius.xl",
        label: "Radio extra grande",
        group: TokenGroup::Radii,
        kind: number(RADIUS_MIN, RADIUS_MAX, 1.0),
    },
    TokenSpec {
        name: "radius.full",
        label: "Radio completo",
        group: TokenGroup::Radii,
        kind: number(RADIUS_MIN, FULL_RADIUS_MAX, 1.0),
    },
    TokenSpec {
        name: "reviu.shadow.dialog",
        label: "Sombra de diálogo",
        group: TokenGroup::Effects,
        kind: shadow(),
    },
    TokenSpec {
        name: "reviu.shadow.menu",
        label: "Sombra de menú",
        group: TokenGroup::Effects,
        kind: shadow(),
    },
    TokenSpec {
        name: "reviu.scrim",
        label: "Velo de fondo",
        group: TokenGroup::Effects,
        kind: color(),
    },
    TokenSpec {
        name: "motion.duration.fast",
        label: "Duración rápida",
        group: TokenGroup::Motion,
        kind: number(DURATION_MIN, DURATION_MAX, 10.0),
    },
    TokenSpec {
        name: "motion.duration.dialog",
        label: "Duración de diálogo",
        group: TokenGroup::Motion,
        kind: number(DURATION_MIN, DURATION_MAX, 10.0),
    },
    TokenSpec {
        name: "motion.duration.normal",
        label: "Duración normal",
        group: TokenGroup::Motion,
        kind: number(DURATION_MIN, DURATION_MAX, 10.0),
    },
    TokenSpec {
        name: "motion.duration.fold",
        label: "Duración de plegado",
        group: TokenGroup::Motion,
        kind: number(DURATION_MIN, DURATION_MAX, 10.0),
    },
    TokenSpec {
        name: "motion.ease.dialog",
        label: "Curva de diálogo",
        group: TokenGroup::Motion,
        kind: choice(),
    },
    TokenSpec {
        name: "motion.ease.standard",
        label: "Curva estándar",
        group: TokenGroup::Motion,
        kind: choice(),
    },
    TokenSpec {
        name: "motion.ease.enter",
        label: "Curva de entrada",
        group: TokenGroup::Motion,
        kind: choice(),
    },
    TokenSpec {
        name: "motion.ease.exit",
        label: "Curva de salida",
        group: TokenGroup::Motion,
        kind: choice(),
    },
    TokenSpec {
        name: "motion.ease.fold",
        label: "Curva de plegado",
        group: TokenGroup::Motion,
        kind: choice(),
    },
];

pub fn catalog() -> &'static [TokenSpec] {
    &CATALOG
}

pub fn token_spec(name: &str) -> Option<&'static TokenSpec> {
    catalog().iter().find(|spec| spec.name == name)
}

pub fn parse_token(spec: &TokenSpec, text: &str) -> Option<String> {
    match spec.kind {
        TokenKind::Color => parse_color(text),
        TokenKind::Number { min, max, .. } => parse_number(text, min, max),
        TokenKind::Font => parse_font(text),
        TokenKind::Shadow => parse_shadow(text),
        TokenKind::Choice(choices) => parse_choice(text, choices),
    }
}

fn parse_number(text: &str, min: f32, max: f32) -> Option<String> {
    let value: f64 = text.trim().parse().ok()?;
    if !value.is_finite() || value < f64::from(min) || value > f64::from(max) {
        return None;
    }
    Some(format_number(value))
}

fn format_number(value: f64) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

fn parse_color(text: &str) -> Option<String> {
    let digits = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let expanded: String = match digits.len() {
        3 | 4 => digits
            .chars()
            .flat_map(|character| {
                let lower = character.to_ascii_lowercase();
                [lower, lower]
            })
            .collect(),
        6 | 8 => digits.to_ascii_lowercase(),
        _ => return None,
    };
    Some(format!("#{expanded}"))
}

fn parse_font(text: &str) -> Option<String> {
    let trimmed = text.trim();
    // zgx reads `$name`, `{name}` and calls such as `alpha(…)` as expressions,
    // and one it cannot parse rejects the whole theme.
    let invalid = |character: char| character.is_control() || "${}()".contains(character);
    if trimmed.is_empty() || trimmed.chars().count() > 100 || trimmed.chars().any(invalid) {
        return None;
    }
    Some(trimmed.to_string())
}

fn parse_shadow(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let [x, y, blur, spread, color] = parts.as_slice() else {
        return None;
    };
    let x: f64 = x.parse().ok()?;
    let y: f64 = y.parse().ok()?;
    let blur: f64 = blur.parse().ok()?;
    let spread: f64 = spread.parse().ok()?;
    if [x, y, blur, spread]
        .iter()
        .any(|value| !value.is_finite() || value.abs() > 200.0)
    {
        return None;
    }
    if blur < 0.0 {
        return None;
    }
    let color = parse_color(color)?;
    Some(format!(
        "{} {} {} {} {color}",
        format_number(x),
        format_number(y),
        format_number(blur),
        format_number(spread)
    ))
}

fn parse_choice(text: &str, choices: &'static [&'static str]) -> Option<String> {
    let trimmed = text.trim();
    if choices.contains(&trimmed) {
        return Some(trimmed.to_string());
    }
    let inner = trimmed.strip_prefix("cubicBezier(")?.strip_suffix(')')?;
    let values: Option<Vec<f64>> = inner
        .split(',')
        .map(|part| {
            part.trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
        })
        .collect();
    let values = values?;
    if values.len() != 4 {
        return None;
    }
    let canonical = format!(
        "cubicBezier({}, {}, {}, {})",
        format_number(values[0]),
        format_number(values[1]),
        format_number(values[2]),
        format_number(values[3])
    );
    choices.contains(&canonical.as_str()).then_some(canonical)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeNameError {
    Empty,
    TooLong,
    Duplicate,
}

const MAX_THEME_NAME_CHARS: usize = 60;

pub fn check_theme_name(
    name: &str,
    themes: &[CustomTheme],
    editing: Option<&ThemeId>,
) -> Result<String, ThemeNameError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(ThemeNameError::Empty);
    }
    if trimmed.chars().count() > MAX_THEME_NAME_CHARS {
        return Err(ThemeNameError::TooLong);
    }
    let folded = trimmed.to_lowercase();
    let clashes_with_included = [Appearance::Dark.base_name(), Appearance::Light.base_name()]
        .into_iter()
        .chain(included_themes().iter().map(|theme| theme.name))
        .any(|included| included.to_lowercase() == folded);
    let clashes_with_custom = themes
        .iter()
        .any(|theme| editing != Some(&theme.id) && theme.name.trim().to_lowercase() == folded);
    // A theme saved before its name was included keeps that name.
    let keeps_saved_name = themes
        .iter()
        .any(|theme| editing == Some(&theme.id) && theme.name.trim().to_lowercase() == folded);
    if (clashes_with_included && !keeps_saved_name) || clashes_with_custom {
        Err(ThemeNameError::Duplicate)
    } else {
        Ok(trimmed.to_string())
    }
}

pub fn free_theme_name(source: &str, themes: &[CustomTheme]) -> String {
    let base = source.trim();
    let base = if base.is_empty() { "Tema" } else { base };
    let mut index: usize = 1;
    loop {
        let suffix = if index == 1 {
            " copia".to_string()
        } else {
            format!(" copia {index}")
        };
        let prefix_chars = MAX_THEME_NAME_CHARS.saturating_sub(suffix.chars().count());
        let prefix: String = base.chars().take(prefix_chars).collect();
        let prefix = prefix.trim_end();
        let candidate = if prefix.is_empty() {
            format!("Tema{suffix}")
        } else {
            format!("{prefix}{suffix}")
        };
        if check_theme_name(&candidate, themes, None).is_ok() {
            return candidate;
        }
        index = index.saturating_add(1);
    }
}

pub fn next_theme_id(themes: &[CustomTheme]) -> ThemeId {
    let taken = |number: u64| {
        let id = format!("theme-{number}");
        themes.iter().any(|theme| theme.id.as_str() == id)
    };
    let highest = themes
        .iter()
        .filter_map(|theme| {
            theme
                .id
                .as_str()
                .strip_prefix("theme-")?
                .parse::<u64>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    // A hand-edited file can hold the last number.
    let number = highest
        .checked_add(1)
        .or_else(|| (1..u64::MAX).find(|number| !taken(*number)))
        .unwrap_or(u64::MAX);
    ThemeId::new(format!("theme-{number}"))
}

pub fn resolve_theme(
    themes: &[CustomTheme],
    id: Option<&ThemeId>,
    appearance: Appearance,
) -> Option<ThemeId> {
    let id = id?;
    if let Some(theme) = themes.iter().find(|theme| &theme.id == id) {
        return (theme.base == appearance).then(|| theme.id.clone());
    }
    included_themes()
        .iter()
        .find(|theme| &theme.id == id)
        .filter(|theme| theme.base == appearance)
        .map(|theme| theme.id.clone())
}

/// The included themes the picker offers. Only a hand-edited file gives a
/// custom theme the id of an included one, and then the custom theme stands
/// in for it.
pub fn offered_included_themes(
    themes: &[CustomTheme],
) -> impl Iterator<Item = &'static IncludedTheme> {
    included_themes()
        .iter()
        .filter(|included| !themes.iter().any(|theme| theme.id == included.id))
}

pub fn valid_tokens(theme: &CustomTheme) -> BTreeMap<String, String> {
    theme
        .tokens
        .iter()
        .filter_map(|(name, text)| {
            let spec = token_spec(name)?;
            let canonical = parse_token(spec, text)?;
            Some((name.clone(), canonical))
        })
        .collect()
}
