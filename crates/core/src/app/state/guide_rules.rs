use crate::domain::settings::Settings;
use crate::domain::workspace::Repo;

use super::{AppState, Effect, Load, save_settings_if_loaded};

pub const GUIDE_DAY_OPTIONS: [u32; 5] = [0, 7, 14, 30, 90];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideRulesState {
    pub general: String,
    pub general_saved: String,
    pub repo: Option<Repo>,
    pub repo_text: String,
    pub repo_saved: String,
    pub repo_load: Load<()>,
}

impl Default for GuideRulesState {
    fn default() -> Self {
        Self {
            general: String::new(),
            general_saved: String::new(),
            repo: None,
            repo_text: String::new(),
            repo_saved: String::new(),
            repo_load: Load::Idle,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoGuideRulesView {
    pub name: String,
    pub text: String,
    pub disabled: bool,
    pub error: Option<String>,
}

pub fn repo_guide_rules_view(state: &AppState) -> Option<RepoGuideRulesView> {
    let rules = &state.guide_rules;
    let repo = rules.repo.as_ref()?;
    let ready = rules.repo_load.ready().is_some();
    let error = match &rules.repo_load {
        Load::Failed(error) => Some(error.clone()),
        _ => None,
    };
    Some(RepoGuideRulesView {
        name: repo.name.clone(),
        text: if ready {
            rules.repo_text.clone()
        } else {
            String::new()
        },
        disabled: !ready,
        error,
    })
}

pub(super) fn settings_loaded(state: &mut AppState, settings: &Settings) {
    state.guide_rules.general = settings.guide_rules.clone();
    state.guide_rules.general_saved = settings.guide_rules.clone();
}

pub(super) fn set_general(state: &mut AppState, text: String) {
    if state.guide_rules.general != text {
        state.guide_rules.general = text;
    }
}

pub(super) fn save_general(state: &mut AppState) -> Vec<Effect> {
    if state.guide_rules.general_saved == state.guide_rules.general {
        return Vec::new();
    }
    if state.settings_load.ready().is_none() {
        return Vec::new();
    }
    state
        .guide_rules
        .general_saved
        .clone_from(&state.guide_rules.general);
    state
        .settings
        .guide_rules
        .clone_from(&state.guide_rules.general);
    vec![Effect::SaveSettings(state.settings.clone())]
}

pub(super) fn set_repo(state: &mut AppState, text: String) {
    if state.guide_rules.repo.is_none() || state.guide_rules.repo_load.ready().is_none() {
        return;
    }
    if state.guide_rules.repo_text != text {
        state.guide_rules.repo_text = text;
    }
}

pub(super) fn save_repo(state: &mut AppState) -> Vec<Effect> {
    let Some(repo) = state.guide_rules.repo.clone() else {
        return Vec::new();
    };
    if state.guide_rules.repo_load.ready().is_none() {
        return Vec::new();
    }
    if state.guide_rules.repo_saved == state.guide_rules.repo_text {
        return Vec::new();
    }
    state
        .guide_rules
        .repo_saved
        .clone_from(&state.guide_rules.repo_text);
    vec![Effect::SaveGuideRules {
        repo,
        rules: state.guide_rules.repo_text.clone(),
    }]
}

pub(super) fn set_days(state: &mut AppState, days: u32) -> Vec<Effect> {
    if !GUIDE_DAY_OPTIONS.contains(&days) || state.settings.guide_days == days {
        return Vec::new();
    }
    state.settings.guide_days = days;
    save_settings_if_loaded(state)
}

pub(super) fn loaded(state: &mut AppState, repo: Repo, result: Result<String, String>) {
    let Some(current) = state.guide_rules.repo.as_ref() else {
        return;
    };
    if current != &repo || !matches!(state.guide_rules.repo_load, Load::Loading) {
        return;
    }
    match result {
        Ok(rules) => {
            state.guide_rules.repo_load = Load::Ready(());
            state.guide_rules.repo_saved.clone_from(&rules);
            state.guide_rules.repo_text = rules;
        }
        Err(error) => {
            state.guide_rules.repo_load = Load::Failed(error);
            state.guide_rules.repo_saved.clear();
            state.guide_rules.repo_text.clear();
        }
    }
}

pub(super) fn repo_loaded(state: &mut AppState, repo: &Repo) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(previous) = state.guide_rules.repo.clone() {
        if previous.root == repo.root {
            return effects;
        }
        if state.guide_rules.repo_load.ready().is_some()
            && state.guide_rules.repo_text != state.guide_rules.repo_saved
        {
            effects.push(Effect::SaveGuideRules {
                repo: previous,
                rules: state.guide_rules.repo_text.clone(),
            });
        }
    }
    state.guide_rules.repo = Some(repo.clone());
    state.guide_rules.repo_text.clear();
    state.guide_rules.repo_saved.clear();
    state.guide_rules.repo_load = Load::Loading;
    effects.push(Effect::LoadGuideRules { repo: repo.clone() });
    effects
}

pub(super) fn repo_failed(state: &mut AppState) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(previous) = state.guide_rules.repo.take()
        && state.guide_rules.repo_load.ready().is_some()
        && state.guide_rules.repo_text != state.guide_rules.repo_saved
    {
        effects.push(Effect::SaveGuideRules {
            repo: previous,
            rules: state.guide_rules.repo_text.clone(),
        });
    }
    state.guide_rules.repo_text.clear();
    state.guide_rules.repo_saved.clear();
    state.guide_rules.repo_load = Load::Idle;
    effects
}
