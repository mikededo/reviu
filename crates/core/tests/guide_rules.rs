use std::path::PathBuf;

use reviu_core::app::state::{
    AppState, Effect, Load, Msg, WorkspaceEntry, repo_guide_rules_view, update,
};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{ChangeId, CommitId, Repo, Revision, Workspace};

fn repo_at(root: &str, name: &str) -> Repo {
    Repo {
        root: PathBuf::from(root),
        name: name.to_string(),
    }
}

fn entry(name: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: Workspace {
            name: name.to_string(),
            path: PathBuf::from(format!("/repo/{name}")),
            head: Revision {
                commit: CommitId::new(format!("{name}-head")),
                change: ChangeId::new(format!("change-{name}")),
                description: format!("{name} description"),
            },
            is_default: name == "default",
            kind: Default::default(),
            active_at: None,
        },
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn loaded_state(repo: &Repo, settings: Settings) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(settings)));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo.clone(), vec![entry("default")]))),
    );
    assert!(
        effects
            .iter()
            .any(|effect| effect == &Effect::LoadGuideRules { repo: repo.clone() })
    );
    state
}

fn load_rules(state: &mut AppState, repo: &Repo, rules: &str) {
    update(
        state,
        Msg::GuideRulesLoaded {
            repo: repo.clone(),
            result: Ok(rules.to_string()),
        },
    );
}

fn save_rules(state: &mut AppState, repo: &Repo, text: &str) -> (u64, String) {
    let effects = update(state, Msg::SaveRepoGuideRules);
    let [
        Effect::SaveGuideRules {
            repo: target,
            request,
            rules,
        },
    ] = effects.as_slice()
    else {
        panic!("expected a rules save: {effects:?}");
    };
    assert_eq!(target, repo);
    assert_eq!(rules, text);
    (*request, rules.clone())
}

#[test]
fn settings_and_repo_rules_save_only_changed_text_once() {
    let repo = repo_at("/repo", "reviu");
    let mut state = loaded_state(
        &repo,
        Settings {
            guide_rules: "General".into(),
            ..Settings::default()
        },
    );
    load_rules(&mut state, &repo, "Repo");
    assert_eq!(state.guide_rules.general, "General");
    assert_eq!(state.guide_rules.repo_text, "Repo");

    assert!(update(&mut state, Msg::SetGuideRules("General".into())).is_empty());
    assert!(update(&mut state, Msg::SaveGuideRules).is_empty());
    assert!(update(&mut state, Msg::SetGuideRules("Nueva".into())).is_empty());
    assert_eq!(state.settings.guide_rules, "General");
    let expected = Settings {
        guide_rules: "Nueva".into(),
        ..Settings::default()
    };
    assert_eq!(
        update(&mut state, Msg::SaveGuideRules),
        vec![Effect::SaveSettings(expected)]
    );
    assert_eq!(state.settings.guide_rules, "Nueva");
    assert!(update(&mut state, Msg::SaveGuideRules).is_empty());
    update(&mut state, Msg::SetGuideRules("Revierte".into()));
    update(&mut state, Msg::SetGuideRules("Nueva".into()));
    assert!(update(&mut state, Msg::SaveGuideRules).is_empty());

    assert!(update(&mut state, Msg::SetRepoGuideRules("Repo".into())).is_empty());
    assert!(update(&mut state, Msg::SaveRepoGuideRules).is_empty());
    assert!(update(&mut state, Msg::SetRepoGuideRules("Otro".into())).is_empty());
    let (request, rules) = save_rules(&mut state, &repo, "Otro");
    assert!(update(&mut state, Msg::SaveRepoGuideRules).is_empty());
    assert_eq!(state.guide_rules.repo_saved, "Repo");
    update(
        &mut state,
        Msg::RepoGuideRulesSaved {
            repo,
            request,
            rules,
            result: Ok(()),
        },
    );
    assert_eq!(state.guide_rules.repo_saved, "Otro");
    assert!(update(&mut state, Msg::SaveRepoGuideRules).is_empty());
}

#[test]
fn guide_days_saves_only_known_options_and_keeps_the_rules_draft_separate() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(&mut state, Msg::SetGuideRules("Borrador".into()));
    assert!(update(&mut state, Msg::SetGuideDays(99)).is_empty());
    assert_eq!(state.settings.guide_days, 14);
    assert!(update(&mut state, Msg::SetGuideDays(14)).is_empty());
    let expected = Settings {
        guide_days: 30,
        ..Settings::default()
    };
    assert_eq!(
        update(&mut state, Msg::SetGuideDays(30)),
        vec![Effect::SaveSettings(expected)]
    );
    assert_eq!(state.settings.guide_rules, "");
    let expected_with_rules = Settings {
        guide_rules: "Borrador".into(),
        guide_days: 30,
        ..Settings::default()
    };
    assert_eq!(
        update(&mut state, Msg::SaveGuideRules),
        vec![Effect::SaveSettings(expected_with_rules)]
    );

    let mut stored = AppState::new();
    update(
        &mut stored,
        Msg::SettingsLoaded(Ok(Settings {
            guide_days: 10,
            ..Settings::default()
        })),
    );
    assert_eq!(stored.settings.guide_days, 10);
    assert!(update(&mut stored, Msg::SetGuideDays(10)).is_empty());
    assert_eq!(stored.settings.guide_days, 10);
}

#[test]
fn a_failed_repo_rules_save_can_be_retried_before_switching_repositories() {
    let repo = repo_at("/repo", "reviu");
    let other = repo_at("/other", "otro");
    let mut state = loaded_state(&repo, Settings::default());
    load_rules(&mut state, &repo, "Viejo");
    update(&mut state, Msg::SetRepoGuideRules("Pendiente".into()));
    let (request, rules) = save_rules(&mut state, &repo, "Pendiente");
    update(
        &mut state,
        Msg::RepoGuideRulesSaved {
            repo: repo.clone(),
            request,
            rules,
            result: Err("disk full".into()),
        },
    );
    assert_eq!(state.guide_rules.repo_saved, "Viejo");
    let field = repo_guide_rules_view(&state).unwrap();
    assert_eq!(field.text, "Pendiente");
    assert_eq!(field.retry_label, Some("Reintentar"));
    assert!(!field.disabled);
    update(
        &mut state,
        Msg::RepoLoaded(Ok((other.clone(), vec![entry("default")]))),
    );
    assert_eq!(state.repo.ready(), Some(&repo));

    let (retry, rules) = save_rules(&mut state, &repo, "Pendiente");
    assert_ne!(request, retry);
    update(
        &mut state,
        Msg::RepoGuideRulesSaved {
            repo,
            request: retry,
            rules,
            result: Ok(()),
        },
    );
    assert_eq!(repo_guide_rules_view(&state).unwrap().retry_label, None);
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((other.clone(), vec![entry("default")]))),
    );
    assert_eq!(state.repo.ready(), Some(&other));
    assert!(effects.contains(&Effect::LoadGuideRules { repo: other }));
}

#[test]
fn failed_repo_rules_load_disables_the_field_and_blocks_writes() {
    let repo = repo_at("/repo", "reviu");
    let other = repo_at("/other", "otro");
    let mut state = loaded_state(&repo, Settings::default());
    update(
        &mut state,
        Msg::GuideRulesLoaded {
            repo: repo.clone(),
            result: Err("denegado".into()),
        },
    );
    let view = repo_guide_rules_view(&state).expect("repo rules view");
    assert!(view.disabled);
    assert_eq!(view.error.as_deref(), Some("denegado"));
    assert_eq!(view.text, "");

    assert!(update(&mut state, Msg::SetRepoGuideRules("Intento".into())).is_empty());
    assert_eq!(state.guide_rules.repo_text, "");
    assert!(update(&mut state, Msg::SaveRepoGuideRules).is_empty());

    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((other.clone(), vec![entry("default")]))),
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SaveGuideRules { .. }))
    );
    assert!(effects.contains(&Effect::LoadGuideRules { repo: other }));
}

#[test]
fn failed_settings_load_keeps_general_rules_session_only() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Err("roto".into())));
    update(&mut state, Msg::SetGuideRules("Sesión".into()));
    assert_eq!(state.guide_rules.general, "Sesión");
    assert!(update(&mut state, Msg::SaveGuideRules).is_empty());
    assert_eq!(state.settings.guide_rules, "");
    assert!(update(&mut state, Msg::SetGuideDays(30)).is_empty());
    assert_eq!(state.settings.guide_days, 30);
}
