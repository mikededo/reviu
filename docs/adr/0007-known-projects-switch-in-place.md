# Known projects switch in place

Status: superseded by [ADR 0008](0008-one-live-project-the-rest-as-overviews.md), which lists every project's workspaces while still loading one fully. The switch in place still holds.

Reviu remembers the repositories it opened and lists them in the sidebar, but keeps loading one at a time. Clicking another project runs the same switch as the folder picker: it waits for pending feedback writes, then replaces the open repository in the current window. The mockup shows workspaces of several projects side by side, which would need every project loaded, watched and refreshed at once, with feedback barriers per project. That is a large change to `AppState` for a gain we have not needed yet, and it would give up the guarantee that one window writes one project's reviews.

The list lives in the global settings as `projects: Vec<Repo>`, ordered by first use so the rows never move under the pointer. Review state was already stored per repository, so remembering a project needs no migration.

## Considered Options

- **Load every known project.** Matches the mockup and a cross-project Home, but multiplies discovery, refresh and save barriers, and changes how the active workspace is identified.
- **Order by last use.** Puts the recent project first, but reorders the sidebar on every switch.
