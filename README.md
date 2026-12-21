# Reviu

Reviu is a desktop app to review what an agent changed in a jj workspace or Git worktree, before or without a pull request.

[Status](docs/STATUS.md) tracks regressions, checks and known limits.

Run `reviu` from any terminal directory. Home shows the current project inside a repository and offers a project picker elsewhere.

Only one Reviu runs at a time: launching it again brings the open window forward. `reviu open [--workspace <path>] [--guide]` shows the workspace that holds the path, on the Guide tab with `--guide`, and starts Reviu if it is not running. Agents run it when they finish a task.

One project is live at a time: the one whose workspace is open, or the one Reviu was launched in. The sidebar also lists the workspaces of every other known project, read at startup, on manual reload, and when their project stops being live. Choose another project from Home with **Abrir proyecto…** or **⌘O**; it switches in the same window. Cancelling or choosing a folder that is not a repository leaves the current project open. Only local repositories are opened.

Known projects live in `~/.reviu/config.toml`, which you can edit by hand: `projects` lists repositories and `roots` lists folders whose direct subfolders are projects when they hold a repository. Reviu adds a repository to `projects` when you open one it did not know.

Reviu checks for new and removed workspaces in the open project every few seconds. Comparisons against the working copy update as files change. While you write a comment, automatic diff updates pause until you save or cancel. To keep the patch fixed while you read, choose two commits. Inactive jj workspaces show the last recorded snapshot until you open them.

Each workspace opens on **Tarea completa**. If the header shows a stack position such as **2 de 3**, click it and choose a level. Reviu suggests the previous level as **Desde** and the selected one as **Hasta**. The active level includes local edits. Adjust either endpoint and press **Comparar**. To return to the whole task, click the revision IDs and choose **Tarea completa**.

When a jj comparison includes large files, Reviu can show the smaller changes first. **Cargando más archivos…** replaces the review count while the full diff loads. You can scroll and navigate; comments and review marks wait for the full diff, including rename detection.

Use **Expandir contexto** above a change to reveal unchanged lines before it. **Expandir contexto hasta el final** shows the rest of the file. Both use the revision on screen.

To comment, click a line number or drag within the same diff hunk and side. On added or removed lines in unified view, you can start anywhere in the margin, including the empty number column and the sign. Shift-click also extends a selection. Saving keeps a local draft.

Use `cargo run -p reviu-desktop` for live UI reloads. Release builds embed the matching UI. After changing Rust or Luau, rebuild and reinstall before testing the installed command.

Run `./check.sh` to verify changes. The test suite lints and type checks the desktop Luau views, so put `luau-lsp` on your `PATH` (verified with [version 1.70.1](https://github.com/JohnnyMorganz/luau-lsp/releases)).

Install with `./scripts/install-app.sh`. It builds the release, installs `Reviu.app` with its icon in `/Applications`, and replaces `~/.cargo/bin/reviu` with a small launcher that runs the app's binary from the current directory. The Dock shows the icon only for an app bundle, so `cargo install` no longer gives the full install. Opened from Spotlight or the Dock, Reviu starts on Home with the project picker. If Reviu is already running, it offers to restart without interrupting the review.

An installed build checks the source repository's `main` on launch and when the window becomes active, at most once every ten minutes. Choose **Actualizar** in the sidebar to build and install from a dedicated clone in Reviu's cache, not a working copy. The build finishes even if you quit Reviu. If it fails, choose **Reintentar** or **Ver registro**. A completed install offers **Reiniciar** if Reviu is still open. Builds without a recorded `origin/main` ancestor, including ordinary `cargo run` builds, do not check for updates.
