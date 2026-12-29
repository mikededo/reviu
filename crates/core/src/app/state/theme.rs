use std::collections::BTreeMap;

use crate::domain::theme::{
    Appearance, CustomTheme, ThemeId, check_theme_name, free_theme_name, next_theme_id,
    offered_included_themes, parse_token, token_spec,
};

use super::{AppState, Effect, save_settings_if_loaded};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeDraft {
    pub theme: CustomTheme,
    pub saved: Option<CustomTheme>,
    pub filter: String,
}

impl ThemeDraft {
    pub fn dirty(&self) -> bool {
        self.saved.as_ref() != Some(&self.theme)
    }
}

impl AppState {
    /// Themes live in the settings file, so nothing can be kept until it loads.
    pub fn can_edit_themes(&self) -> bool {
        self.settings_load.ready().is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeSource {
    Base(Appearance),
    Included(ThemeId),
    Custom(ThemeId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeMsg {
    Create(ThemeSource),
    Edit(ThemeId),
    Rename(String),
    SetToken {
        token: String,
        value: String,
    },
    ResetToken(String),
    Filter(String),
    Save,
    Discard,
    Delete(ThemeId),
    Assign {
        appearance: Appearance,
        theme: Option<ThemeId>,
    },
    UseDefault,
}

pub(super) fn theme_update(state: &mut AppState, msg: ThemeMsg) -> Vec<Effect> {
    if matches!(msg, ThemeMsg::Discard) {
        state.theme_draft = None;
        return Vec::new();
    }
    if !state.can_edit_themes() {
        return Vec::new();
    }
    match msg {
        ThemeMsg::Create(source) => create(state, source),
        ThemeMsg::Edit(id) => edit(state, id),
        ThemeMsg::Rename(name) => {
            if let Some(draft) = state.theme_draft.as_mut() {
                draft.theme.name = name;
            }
            Vec::new()
        }
        ThemeMsg::SetToken { token, value } => {
            let Some(spec) = token_spec(&token) else {
                return Vec::new();
            };
            let Some(canonical) = parse_token(spec, &value) else {
                return Vec::new();
            };
            if let Some(draft) = state.theme_draft.as_mut() {
                draft.theme.tokens.insert(spec.name.to_string(), canonical);
            }
            Vec::new()
        }
        ThemeMsg::ResetToken(name) => {
            if let Some(draft) = state.theme_draft.as_mut() {
                draft.theme.tokens.remove(&name);
            }
            Vec::new()
        }
        ThemeMsg::Filter(filter) => {
            if let Some(draft) = state.theme_draft.as_mut() {
                draft.filter = filter;
            }
            Vec::new()
        }
        ThemeMsg::Save => save(state),
        ThemeMsg::Discard => Vec::new(),
        ThemeMsg::Delete(id) => delete(state, id),
        ThemeMsg::Assign { appearance, theme } => {
            match appearance {
                Appearance::Dark => state.settings.dark_theme = theme,
                Appearance::Light => state.settings.light_theme = theme,
            }
            save_settings_if_loaded(state)
        }
        ThemeMsg::UseDefault => {
            state.theme_draft = None;
            state.settings.dark_theme = shipped_default(state, Appearance::Dark);
            state.settings.light_theme = shipped_default(state, Appearance::Light);
            save_settings_if_loaded(state)
        }
    }
}

/// The default theme, or the base one when a custom theme holds its id: the
/// menu must land on colours that ship with Reviu, whatever the file says.
fn shipped_default(state: &AppState, appearance: Appearance) -> Option<ThemeId> {
    let default = appearance.default_theme();
    let replaced = state
        .settings
        .themes
        .iter()
        .any(|theme| theme.id == default);
    (!replaced).then_some(default)
}

fn create(state: &mut AppState, source: ThemeSource) -> Vec<Effect> {
    if state.theme_draft.as_ref().is_some_and(ThemeDraft::dirty) {
        return Vec::new();
    }
    let (base, source_name, tokens) = match source {
        ThemeSource::Base(appearance) => (
            appearance,
            appearance.base_name().to_string(),
            BTreeMap::new(),
        ),
        ThemeSource::Included(id) => {
            let Some(theme) =
                offered_included_themes(&state.settings.themes).find(|theme| theme.id == id)
            else {
                return Vec::new();
            };
            (theme.base, theme.name.to_string(), theme.tokens.clone())
        }
        ThemeSource::Custom(id) => {
            let Some(theme) = state.settings.themes.iter().find(|theme| theme.id == id) else {
                return Vec::new();
            };
            (theme.base, theme.name.clone(), theme.tokens.clone())
        }
    };
    let id = next_theme_id(&state.settings.themes);
    let name = free_theme_name(&source_name, &state.settings.themes);
    state.theme_draft = Some(ThemeDraft {
        theme: CustomTheme {
            id,
            name,
            base,
            tokens,
        },
        saved: None,
        filter: String::new(),
    });
    Vec::new()
}

fn edit(state: &mut AppState, id: ThemeId) -> Vec<Effect> {
    if state.theme_draft.as_ref().is_some_and(ThemeDraft::dirty) {
        return Vec::new();
    }
    let Some(theme) = state
        .settings
        .themes
        .iter()
        .find(|theme| theme.id == id)
        .cloned()
    else {
        return Vec::new();
    };
    state.theme_draft = Some(ThemeDraft {
        theme: theme.clone(),
        saved: Some(theme),
        filter: String::new(),
    });
    Vec::new()
}

fn save(state: &mut AppState) -> Vec<Effect> {
    let (mut theme, saved_id) = {
        let Some(draft) = state.theme_draft.as_ref() else {
            return Vec::new();
        };
        let editing = draft.saved.as_ref().map(|saved| &saved.id);
        let Ok(name) = check_theme_name(&draft.theme.name, &state.settings.themes, editing) else {
            return Vec::new();
        };
        let mut theme = draft.theme.clone();
        theme.name = name;
        (theme, draft.saved.as_ref().map(|saved| saved.id.clone()))
    };
    state.theme_draft = None;
    match saved_id {
        Some(id) => {
            theme.id = id;
            if let Some(slot) = state
                .settings
                .themes
                .iter_mut()
                .find(|item| item.id == theme.id)
            {
                *slot = theme;
            } else {
                state.settings.themes.push(theme);
            }
        }
        None => {
            let id = theme.id.clone();
            let base = theme.base;
            state.settings.themes.push(theme);
            match base {
                Appearance::Dark => state.settings.dark_theme = Some(id),
                Appearance::Light => state.settings.light_theme = Some(id),
            }
        }
    }
    save_settings_if_loaded(state)
}

fn delete(state: &mut AppState, id: ThemeId) -> Vec<Effect> {
    state.settings.themes.retain(|theme| theme.id != id);
    let open_theme = state.theme_draft.as_ref().is_some_and(|draft| {
        draft.theme.id == id || draft.saved.as_ref().is_some_and(|saved| saved.id == id)
    });
    if open_theme {
        state.theme_draft = None;
    }
    if state.settings.dark_theme.as_ref() == Some(&id) {
        state.settings.dark_theme = Some(Appearance::Dark.default_theme());
    }
    if state.settings.light_theme.as_ref() == Some(&id) {
        state.settings.light_theme = Some(Appearance::Light.default_theme());
    }
    save_settings_if_loaded(state)
}
