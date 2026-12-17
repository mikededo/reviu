use std::path::Path;

use super::{AppState, Effect, save_settings_if_loaded};

/// Adds the open repository to the known projects, in the order they were
/// first opened, so the sidebar rows never move when the reader switches.
pub(super) fn remember_open(state: &mut AppState) -> Vec<Effect> {
    if state.settings_load.ready().is_none() {
        return Vec::new();
    }
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let projects = &mut state.settings.projects;
    match projects.iter_mut().find(|known| known.root == repo.root) {
        Some(known) if known.name == repo.name => return Vec::new(),
        Some(known) => known.name = repo.name,
        None => projects.push(repo),
    }
    save_settings_if_loaded(state)
}

/// Forgetting only edits Reviu's list. The open project stays, because
/// loading it would add it again.
pub(super) fn forget(state: &mut AppState, root: &Path) -> Vec<Effect> {
    if state.repo.ready().is_some_and(|repo| repo.root == root) {
        return Vec::new();
    }
    let before = state.settings.projects.len();
    state.settings.projects.retain(|known| known.root != root);
    if state.settings.projects.len() == before {
        return Vec::new();
    }
    save_settings_if_loaded(state)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::app::state::{AppState, Effect, Load, Msg, update};
    use crate::domain::settings::Settings;
    use crate::domain::workspace::Repo;

    fn repo(name: &str) -> Repo {
        Repo {
            root: PathBuf::from(format!("/src/{name}")),
            name: name.to_string(),
        }
    }

    fn loaded(projects: Vec<Repo>) -> AppState {
        let mut state = AppState::new();
        update(
            &mut state,
            Msg::SettingsLoaded(Ok(Settings {
                projects,
                ..Settings::default()
            })),
        );
        state
    }

    fn saved_projects(effects: &[Effect]) -> Option<Vec<Repo>> {
        effects.iter().find_map(|effect| match effect {
            Effect::SaveSettings(settings) => Some(settings.projects.clone()),
            _ => None,
        })
    }

    #[test]
    fn a_loaded_repository_is_appended_and_saved() {
        let mut state = loaded(vec![repo("lim")]);

        let effects = update(
            &mut state,
            Msg::RepoLoaded(Ok((repo("shop"), Vec::new()))),
        );

        assert_eq!(
            saved_projects(&effects),
            Some(vec![repo("lim"), repo("shop")])
        );
    }

    #[test]
    fn reopening_a_known_repository_keeps_the_order_and_saves_nothing() {
        let mut state = loaded(vec![repo("lim"), repo("shop")]);

        let effects = update(&mut state, Msg::RepoLoaded(Ok((repo("lim"), Vec::new()))));

        assert_eq!(saved_projects(&effects), None);
        assert_eq!(state.settings.projects, vec![repo("lim"), repo("shop")]);
    }

    #[test]
    fn a_repository_loaded_before_the_settings_is_kept_when_they_arrive() {
        let mut state = AppState::new();
        state.settings_load = Load::Loading;
        let early = update(
            &mut state,
            Msg::RepoLoaded(Ok((repo("shop"), Vec::new()))),
        );
        assert_eq!(saved_projects(&early), None);

        let effects = update(
            &mut state,
            Msg::SettingsLoaded(Ok(Settings {
                projects: vec![repo("lim")],
                ..Settings::default()
            })),
        );

        assert_eq!(
            saved_projects(&effects),
            Some(vec![repo("lim"), repo("shop")])
        );
    }

    #[test]
    fn forgetting_a_project_saves_the_shorter_list() {
        let mut state = loaded(vec![repo("lim"), repo("shop")]);

        let effects = update(&mut state, Msg::ForgetProject(repo("lim").root));

        assert_eq!(saved_projects(&effects), Some(vec![repo("shop")]));
    }

    #[test]
    fn the_open_project_cannot_be_forgotten() {
        let mut state = loaded(vec![repo("lim")]);
        update(&mut state, Msg::RepoLoaded(Ok((repo("lim"), Vec::new()))));

        let effects = update(&mut state, Msg::ForgetProject(repo("lim").root));

        assert!(effects.is_empty());
        assert_eq!(state.settings.projects, vec![repo("lim")]);
    }
}
