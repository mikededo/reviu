use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use crate::domain::{files::relative_time, workspace::CommitId};

use super::state::{AppState, Effect, Load, RestartState, Route, Tab, UpdateNotice};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCommits {
    pub target_time: i64,
    pub subjects: Vec<String>,
}

/// What a section shows until the reader asks for every change.
pub const HIGHLIGHTS_PER_SECTION: usize = 3;

#[derive(Debug, PartialEq, Eq)]
pub struct ReleaseSection {
    pub heading: &'static str,
    pub items: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReleaseNotes {
    time: i64,
    pub sections: Vec<ReleaseSection>,
    /// Asks for the changes the highlights leave out, if they leave any.
    pub expand: Option<String>,
    pub internal: Option<String>,
}

impl From<UpdateCommits> for ReleaseNotes {
    fn from(commits: UpdateCommits) -> Self {
        let mut sections = [
            ("feat", "Novedades", Vec::new()),
            ("fix", "Correcciones", Vec::new()),
            ("perf", "Rendimiento", Vec::new()),
        ];
        let mut count = 0;
        for subject in &commits.subjects {
            if let Some((kind, title)) = conventional_subject(subject)
                && let Some((_, _, items)) = sections.iter_mut().find(|(key, ..)| *key == kind)
            {
                let mut chars = title.chars();
                if let Some(first) = chars.next() {
                    items.push(first.to_uppercase().collect::<String>() + chars.as_str());
                }
            } else {
                count += 1;
            }
        }
        let sections: Vec<_> = sections
            .into_iter()
            .filter(|(_, _, items)| !items.is_empty())
            .map(|(_, heading, items)| ReleaseSection { heading, items })
            .collect();
        let visible: usize = sections.iter().map(|section| section.items.len()).sum();
        let expand = sections
            .iter()
            .any(|section| section.items.len() > HIGHLIGHTS_PER_SECTION)
            .then(|| format!("Ver los {visible} cambios"));
        let internal = match (sections.is_empty(), count) {
            (false, 0) => None,
            (false, 1) => Some("y 1 cambio interno más".into()),
            (false, n) => Some(format!("y {n} cambios internos más")),
            (true, 0) => Some("Sin cambios nuevos".into()),
            (true, 1) => Some("1 cambio interno".into()),
            (true, n) => Some(format!("{n} cambios internos")),
        };
        Self {
            time: commits.target_time,
            sections,
            expand,
            internal,
        }
    }
}

fn conventional_subject(subject: &str) -> Option<(&str, &str)> {
    let (prefix, title) = subject.split_once(": ")?;
    let prefix = prefix.strip_suffix('!').unwrap_or(prefix);
    let kind = match prefix.split_once('(') {
        Some((kind, scope)) => {
            let scope = scope.strip_suffix(')')?;
            (!scope.is_empty() && !scope.contains(['(', ')'])).then_some(kind)?
        }
        None => prefix,
    };
    let title = title.trim();
    (!title.is_empty()).then_some((kind, title))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Changelog {
    pub head: Option<CommitId>,
    now: i64,
    by_target: BTreeMap<CommitId, Load<Arc<ReleaseNotes>>>,
}

impl Changelog {
    pub fn loaded(&mut self, target: CommitId, commits: Option<UpdateCommits>) {
        if let Some(entry @ Load::Loading) = self.by_target.get_mut(&target) {
            *entry = match commits {
                Some(commits) => Load::Ready(Arc::new(commits.into())),
                None => Load::Failed("No se pudo cargar la lista de cambios".into()),
            };
        }
    }
}

pub(super) fn request(state: &mut AppState, now: i64) -> Vec<Effect> {
    state.changelog.now = now;
    let Some(target) = details_target(state).cloned() else {
        return Vec::new();
    };
    match state.changelog.by_target.get(&target) {
        Some(Load::Loading | Load::Ready(_)) => Vec::new(),
        _ => {
            state
                .changelog
                .by_target
                .insert(target.clone(), Load::Loading);
            vec![Effect::LoadUpdateDetails(target)]
        }
    }
}

fn details_target(state: &AppState) -> Option<&CommitId> {
    match &state.installed_update {
        Some(update) => update.commit.as_ref(),
        None if state.update_notice.is_some() => state.changelog.head.as_ref(),
        None => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStage {
    Available,
    Updating,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateIntent {
    Install,
    Restart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateDetails {
    pub stage: UpdateStage,
    pub label: &'static str,
    pub action: Option<(&'static str, UpdateIntent)>,
    pub refusal: Option<&'static str>,
    pub target: Option<CommitId>,
    pub title: &'static str,
    /// What happens next, or what the reader can do meanwhile.
    pub hint: &'static str,
    pub version: Option<String>,
    pub message: Option<String>,
    pub notes: Option<Arc<ReleaseNotes>>,
}

pub fn details(state: &AppState) -> Option<UpdateDetails> {
    let (stage, title, hint, action) = match (state.installed_update.is_some(), state.update_notice)
    {
        (true, _) => (
            UpdateStage::Ready,
            "Actualización lista",
            "Reinicia Reviu para usarla",
            Some(("Reiniciar", UpdateIntent::Restart)),
        ),
        (false, Some(UpdateNotice::Available)) => (
            UpdateStage::Available,
            "Nueva versión disponible",
            "Puedes seguir trabajando mientras se instala",
            Some(("Actualizar", UpdateIntent::Install)),
        ),
        (false, Some(UpdateNotice::Updating)) => (
            UpdateStage::Updating,
            "Actualizando Reviu",
            "Puedes seguir trabajando",
            None,
        ),
        (false, Some(UpdateNotice::Failed)) => (
            UpdateStage::Failed,
            "No se pudo actualizar",
            "Sigues en la versión anterior",
            Some(("Reintentar", UpdateIntent::Install)),
        ),
        (false, None) => return None,
    };
    let label = match stage {
        UpdateStage::Ready => "Reviu actualizado: reinicia para usarlo",
        _ => title,
    };
    let refusal = match state.installed_update.as_ref().map(|update| update.restart) {
        Some(RestartState::UnsavedWork) => {
            Some("Hay texto sin guardar. Guárdalo o reinicia igualmente y se perderá.")
        }
        Some(RestartState::SettingsNotSaved) => {
            Some("Los ajustes aún no se han guardado. Si reinicias igualmente, se perderán.")
        }
        _ => None,
    };
    let target = details_target(state);
    let (notes, message) = match target.and_then(|id| state.changelog.by_target.get(id)) {
        Some(Load::Ready(notes)) => (Some(notes.clone()), None),
        Some(Load::Failed(message)) => (None, Some(message.clone())),
        _ if target.is_some() => (None, Some("Cargando cambios…".into())),
        _ => (None, Some("No se pudo cargar la lista de cambios".into())),
    };
    let version = target.map(|id| {
        let hash: String = id.as_str().chars().take(8).collect();
        match &notes {
            Some(notes) => format!(
                "{hash} · {}",
                relative_time(notes.time, state.changelog.now)
            ),
            None => hash,
        }
    });
    Some(UpdateDetails {
        stage,
        label,
        action,
        refusal,
        target: target.cloned(),
        title,
        hint,
        version,
        message,
        notes,
    })
}

/// The checkout on screen, for the window that replaces this one after an update.
/// Home and a bookmark without a checkout have none: that window starts on Home.
pub fn reopen_after_restart(state: &AppState) -> Option<(PathBuf, Tab)> {
    let Route::Workspace { name, tab } = &state.route else {
        return None;
    };
    let entry = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?;
    Some((entry.workspace.checkout_path()?.to_path_buf(), *tab))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::{Msg, update};

    fn commits(subjects: &[&str]) -> UpdateCommits {
        UpdateCommits {
            target_time: 0,
            subjects: subjects.iter().map(|text| text.to_string()).collect(),
        }
    }

    #[test]
    fn conventional_subjects_keep_order_inside_their_sections() {
        let notes = ReleaseNotes::from(commits(&[
            "perf(cache)!: skip repeats",
            "fix!: restore focus",
            "feat: show changes",
            "feat(ui): add shortcut",
            "docs(ui): write notes",
            "Fix something",
            "",
            "feat(bad: incomplete scope",
            "feat:   ",
        ]));
        assert_eq!(
            notes.sections,
            [
                ReleaseSection {
                    heading: "Novedades",
                    items: vec!["Show changes".into(), "Add shortcut".into()],
                },
                ReleaseSection {
                    heading: "Correcciones",
                    items: vec!["Restore focus".into()],
                },
                ReleaseSection {
                    heading: "Rendimiento",
                    items: vec!["Skip repeats".into()],
                },
            ]
        );
        assert_eq!(notes.internal.as_deref(), Some("y 5 cambios internos más"));
        for (subjects, expected) in [
            (&["feat: add"][..], None),
            (
                &["feat: add", "docs: explain"],
                Some("y 1 cambio interno más"),
            ),
            (&[], Some("Sin cambios nuevos")),
            (&["docs: explain"], Some("1 cambio interno")),
            (
                &["docs: explain", "chore: tidy"],
                Some("2 cambios internos"),
            ),
        ] {
            assert_eq!(
                ReleaseNotes::from(commits(subjects)).internal.as_deref(),
                expected
            );
        }
    }

    #[test]
    fn a_long_section_keeps_every_change_behind_one_action() {
        let fixes: Vec<_> = (0..5).map(|index| format!("fix: repair {index}")).collect();
        let mut subjects: Vec<_> = fixes.iter().map(String::as_str).collect();
        subjects.push("feat: add");
        let notes = ReleaseNotes::from(commits(&subjects));
        assert_eq!(notes.sections[1].items.len(), 5);
        assert_eq!(notes.expand.as_deref(), Some("Ver los 6 cambios"));
        let short = ReleaseNotes::from(commits(&["fix: a", "fix: b", "fix: c", "feat: d"]));
        assert_eq!(short.expand, None);
    }

    #[test]
    fn details_follow_the_notice_and_cache_each_requested_target() {
        let mut state = AppState::new();
        let remote = CommitId::new("123456789");
        assert!(
            update(
                &mut state,
                Msg::UpdateChecked {
                    current: CommitId::new("old"),
                    remote: remote.clone(),
                }
            )
            .is_empty()
        );
        assert_eq!(details(&state).unwrap().title, "Nueva versión disponible");
        let open = |state: &mut AppState| update(state, Msg::UpdateDetailsRequested(3600));
        assert_eq!(
            open(&mut state),
            [Effect::LoadUpdateDetails(remote.clone())]
        );
        assert_eq!(
            details(&state).unwrap().message.as_deref(),
            Some("Cargando cambios…")
        );
        assert!(open(&mut state).is_empty());
        update(
            &mut state,
            Msg::UpdateDetailsLoaded {
                target: remote,
                commits: Some(commits(&["feat: add"])),
            },
        );
        assert!(open(&mut state).is_empty());
        assert_eq!(
            details(&state).unwrap().version.as_deref(),
            Some("12345678 · hace 1 h")
        );

        update(&mut state, Msg::UpdateRequested);
        assert_eq!(details(&state).unwrap().title, "Actualizando Reviu");
        update(&mut state, Msg::UpdateBuildFinished { succeeded: false });
        assert_eq!(details(&state).unwrap().title, "No se pudo actualizar");

        let installed = CommitId::new("fedcba98");
        assert!(
            update(
                &mut state,
                Msg::BuildInstalled {
                    build: "build".into(),
                    bundle: "Reviu.app".into(),
                    commit: Some(installed.clone()),
                }
            )
            .is_empty()
        );
        let view = details(&state).unwrap();
        assert_eq!(view.title, "Actualización lista");
        assert!(view.notes.is_none());
        assert_eq!(
            open(&mut state),
            [Effect::LoadUpdateDetails(installed.clone())]
        );
        update(
            &mut state,
            Msg::UpdateDetailsLoaded {
                target: installed.clone(),
                commits: None,
            },
        );
        assert_eq!(
            details(&state).unwrap().message.as_deref(),
            Some("No se pudo cargar la lista de cambios")
        );
        assert_eq!(open(&mut state), [Effect::LoadUpdateDetails(installed)]);
        assert!(open(&mut state).is_empty());
    }
}
