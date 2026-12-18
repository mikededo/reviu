# 0008. One live project, the others as overviews

Supersedes part of [ADR 0007](0007-known-projects-switch-in-place.md). Reviu still loads one project at a time, but the sidebar now shows the workspaces of every known project, not only the open one. The reader wants to open Reviu and see everything waiting for review, across repositories.

Only one project is live: the one whose workspace is open, or the one Reviu was launched in. The others are overviews: their workspaces, reviews and change counts, read once with no snapshot.

- The live project keeps the whole machinery as it is: refresh, discovery, recovery of drafts, feedback delivery, the diff cache. None of it learns about several repositories, and one window still writes one live project's drafts and feedback. The cost: an overview does not refresh on its own. It is read at start, on a manual reload and when its project stops being live.
- Opening a workspace of another project goes through the existing switch, which waits for pending writes. The cost: the first open in another project pays a repository read, about as long as a reload.
- Marking reviewed and hiding work on overview rows. They are single review writes through `ReviewStore`, and the switch already waits for them before it reads that project.
- The list of projects moves from `settings.json` to `~/.reviu/config.toml`, which the reader edits by hand: `projects` lists repositories and `roots` lists folders whose repositories are projects too. Reviu also appends to it when it opens a new project, so it is TOML written with `toml_edit`, which keeps the reader's comments and order. The old `settings.projects` is copied into the config once, when the config has no `projects` key. Review state and guides stay in the data directory; they are not configuration.

## Considered Options

- **Load every project live.** Rejected again for the reasons in ADR 0007: discovery, refresh and save barriers per project, and a new way to identify the active workspace.
- **YAML or JSON config.** YAML writers lose comments and `serde_yaml` is no longer maintained. JSON needs no new dependency, but has no comments and every write rewrites the file.
