# Reviu

Reviu is a desktop app to review what an agent changed in a jj workspace or Git worktree, before or without a pull request.

[Review workflow status](docs/STATUS.md) tracks reported problems, verification and outstanding work.

Run `reviu` from any terminal directory. Home shows the current project inside a repository and offers a project picker elsewhere.

Each window shows one project. Choose another from Home with **Abrir proyecto…** or **⌘O**; it switches in the same window. Cancelling or choosing a folder that is not a repository leaves the current project open. Only local repositories are opened; Reviu keeps no recent-project list and does not scan folders for repositories.

Use **Expandir contexto** above a change to reveal unchanged lines before it. **Expandir contexto hasta el final** shows the rest of the file. Both use the revision on screen.

To comment, click a line number or drag from one line number to another within the same diff hunk and side. Shift-click also extends a selection. Saving keeps a local draft.

Use `cargo run -p reviu-desktop` for live UI reloads. Release builds embed the matching UI. After changing Rust or Luau, rebuild and reinstall the release executable before testing the installed command.
