# Reviu

Reviu is a desktop app to review what an agent changed in a jj workspace or Git worktree, before or without a pull request.

Run `reviu` from any terminal directory. Inside a repository it opens that project at launch; outside one it opens an empty state where you can choose a project.

Each window shows one project. Choose another from Home with **Abrir proyecto…** or **⌘O**; it switches in the same window. Cancelling or choosing a folder that is not a repository leaves the current project open. Only local repositories are opened; Reviu keeps no recent-project list and does not scan folders for repositories.
