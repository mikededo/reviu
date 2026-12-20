# Product

Reviu is where I read what an agent changed and decide what feedback to give, before or without a pull request. T3 is where the conversation lives. Reviu does not replace it, and it does not edit code.

The test for every feature: does it help me find the change, understand it, or return feedback with less friction? If not, it stays out.

See [status](STATUS.md) for verification and known limits.

## First cut

1. Launch `reviu` inside a jj workspace, a Git checkout or a linked Git worktree. See the repository's workspaces even without a thread. Prefer jj in colocated repositories.
2. Open one workspace and read its diff: changed-files tree, all files in one scroll, unified or split, with long lines wrapped or not.
3. Mark files as seen and a workspace as reviewed. Hide a workspace. The state survives a restart.
4. Home, command palette, both themes.

## Review interactions

- Open Reviu with every project I review. The list lives in `~/.reviu/config.toml`: `projects` names repositories and `roots` names folders whose direct children that hold a jj or Git repository are projects too. In the sidebar, declared projects keep their order and discovered ones follow by name. Home orders by activity instead: its five workspaces and its projects lead with the latest written head (jj's last snapshot, Git's last commit). Reviu appends a repository to `projects` the first time it opens it, from the launch folder, Home or `⌘O`, without touching my comments. *Quitar de la lista* removes a declared project; a discovered one leaves only with its root. The sidebar shows the workspaces of every project. One project is live at a time and the others are overviews, read at start, on reload and when they stop being live ([ADR 0008](adr/0008-one-live-project-the-rest-as-overviews.md)). Opening a workspace of another project switches to it in the current window, after pending writes. Cancellation or an invalid folder leaves the current project open. Launch on Home both inside and outside a repository. A project is a local repository, not a workspace.
- **First launch.** Bare `reviu` starts on Home, inside or outside a repository, even when launched from a T3 thread. Only one Reviu runs at a time ([ADR 0009](adr/0009-one-instance-behind-a-socket.md)).
- **Bare relaunch.** With Reviu already running, bare `reviu` brings the window forward on the current directory's project Home, whether or not a T3 thread is supplied. Outside a repository it brings the window forward where it was. A threaded relaunch can record a checkout handoff without opening the workspace.
- **Explicit open.** `reviu open [--workspace <path>] [--guide]` opens the workspace that holds the path (the current directory by default), on the Guide tab with `--guide`, starting Reviu if needed. It waits for review writes and never discards a draft. If the project changes, the previous project becomes an overview and a stacked workspace opens on its own changes. If the checkout is unavailable, Reviu lists workspaces once more, then shows a notice if it still cannot open it; navigating while it waits cancels the request. The command waits for the outcome: exit 0 prints the opened workspace (or usage for `--help`), exit 1 reports the failure and lists workspaces when there was no match, and exit 2 reports invalid usage.
- Keep workspaces with no changes accessible. Explain the empty comparison and offer an option to hide empty workspaces. Loading and failed comparisons are not empty.
- `⌘,` opens settings. Preferences live in `~/.reviu/config.toml` next to the project list, so I can edit them by hand; custom themes stay in the app's data directory. File kinds follow the rules in [Decided](#decided). Following Geld's categories, distinguish dependency lockfiles from generated code and build output. Never mark hidden paths as reviewed.
- Create, duplicate, edit and delete named themes. Every design token can change: colours, syntax, type, spacing, sizes, radii, shadows and motion. Each theme starts from Zeron Dark or GitHub Light, and System can use a different theme for each appearance. Themes are saved globally, not per project. Importing and exporting themes is outside this feature.
- Browse every file of the open workspace in the Código tab, not only the changed ones, with several open at once and highlighted syntax. It is for reading what surrounds a change. It shows the files as they are on disk, including edits without a commit, and leaves ignored files out. Open files last for the session. Language-server features, editing, comments on these files and search inside them are outside this feature.
- Highlight syntax in the diff and support local draft comments on files, lines and ranges. A file comment belongs to its path, even when the file is folded or binary. The comments panel shows the whole pending review: drafts grouped by file with their excerpts, comments on the guide, and a general note stored with the review. Withdrawing an item removes it locally before any send. Keep the current project, its drafts and the note available if a write fails. A project switch or Home reload can finish once the affected review saves successfully. Trying to switch projects or reload Home again retries a failed feedback write without changing its text.
- Choose an existing thread or start a new one from the comments panel. Copy and Send use the same review message. Leave new or edited feedback local if it changed while the send was pending, even when I visit Home before saving an open edit. Clear only what was delivered and show the receipt and thread link in the panel. Renaming a workspace does not let me send again while the same checkout is still sending.
- Read the workspace's guide as a sequence of stops. Without one, show the empty Guide and offer to request it from a thread. Reviu never starts a generation job by itself.
- Open the header range to compare two of the latest 100 ancestors or compare against the working copy. Start each visit with the whole task, except for a workspace stacked on another: it starts with its own changes, from its parent's tip. Keep the chosen base on reload. If a saved review cannot be resolved, explain the problem and keep the last successful comparison visible.
- Detect a local stack from Git branches and worktrees or jj bookmarks and workspaces, as a tree: a level can have several children, as stacked pull requests on one base do. Stack discovery and browsing leave the last chosen diff in place. Choosing a level shows its own changes at once, from its parent: local edits for the active level, fixed commits for the others. The comparison dialog stays available to change either endpoint. Remote PR metadata is outside this feature.
- The sidebar always lists workspaces; the bookmarks or branches inside a workspace's own changes are a level below. A workspace whose own changes hold two or more of them, on different commits, can unfold them as rows, one per commit, folded by default. Each row shows its own changes from the level below it, and choosing it opens the workspace on that level, as the stack popover does. Home and the palette list only workspaces.
- Review the displayed comparison. Marking a historical endpoint reviewed leaves newer work pending. Keep local drafts on the workspace and show outdated anchors when their lines no longer match.
- Expand omitted context above, between and below changed blocks, up to the whole file. Use the same revisions as the displayed comparison in Git and jj. Keep the visible line in place and preserve draft anchors and seen state. Folding a file is a separate action.

## Next

- Custom themes as files in `~/.reviu/themes/`, next to the config.
- Thread state in the header: whether the agent is working, links to the issue and the pull request.

## Out

- Editing code, staging files, moving commits, creating or removing workspaces, or fetching remote changes.
- Managing issues or pull requests. Links only.
- Generating guides automatically.
- A day view across workspaces, a pull-request panel, GitLens-style history.

## Decided

- Discover new and removed local workspaces on Home and while reading. Refresh the open working copy automatically, including comparisons against a chosen base. Leave two fixed endpoints alone. Keep the current review, file selection and filter through updates. Pause automatic changes to the open diff while the reader writes a comment. Resume after save or cancel. Return Home if the active workspace disappears. Keep it accessible while a composer is open or a draft write is pending or failed, so the reader can recover the text. If a workspace is renamed while writing, keep a saved draft under the original name during automatic discovery. If another workspace takes that name, it inherits the review and loads its own files. Manual reload remains available.
- Switching workspaces displays the last available diff immediately and refreshes it in the background. The header and file pane keep their positions while loading.
- Git review includes committed changes since the fork point and the current local edits, including non-ignored new files. When no trunk is known, show local changes against HEAD.
- Feedback goes to the agent's T3 thread, never to GitHub.
- The guide is optional and requested per workspace ([ADR 0003](adr/0003-guide-is-json-written-on-demand.md)).
- Never select a target based on recency. If I have not chosen a destination, prefer the thread that handed over this checkout with `reviu open` or a bare relaunch, if it is still listed. Fall back to the last listed destination for the same checkout, then the only thread known to be in this checkout. With no link to a thread, I choose. Starting a new thread makes it my choice for the review session. A list that has not seen it yet does not redirect the next send. If there is no suitable thread, choose *Nuevo hilo* to start one.
- If the delivery check finds a thread waiting for my answer, it blocks the send. T3 can still take the message as an answer if a question arrives between the check and the send. Reviu says so and keeps my feedback. If delivery cannot be confirmed, Reviu also keeps the feedback and asks me to check the thread before sending again.
- The guide serves three purposes: teach me the subject of the change when I need it (for example, a tax rule), show how the code implements it, and show how the agent worked, so that a wrong pattern can become a guideline. Its depth follows how hard the idea is, not how many lines changed.
- The thread that made the change writes its guide when possible, because it knows the reasons. Another agent may write it if that thread is gone, and the guide then says which reasons are unknown. The agent chooses components from a shared set.
- The guide shows what the agent decided and the reason it gave. It does not judge the work: I spot the wrong patterns and say so with an ordinary comment, with no special action. There is no `Ok` response: I comment or mark a stop as read. Reading every stop marks neither the files as seen nor the work as reviewed. Marking it reviewed is the action at the end of the guide.
- The guide explains finished work; it is not where the plan is defined. The agent may leave its own questions and clarifications, and I answer them with an ordinary comment.
- `reviu guide brief` tells the agent how to write a guide and lists the components. I can add my own rules in settings, general or for one repository; the repository's win if they conflict. Reviu stores both and includes them in the request to the agent that writes the guide. Subject rules, such as how to cite a tax source, belong to the reviewed repository or to those rules, not to the guide format.
- Reviu lists at the end the files no stop explains. That is information, not a fault: a guide does not need to cover everything.
- Code often changes after the guide is written. The thread that wrote it updates it as it keeps working. Reviu shows a badge when it is out of date, with an action to ask for the update. Comments survive, and a stop whose code did not change stays read.
- I ask for a guide, or its update, with one click and no questions. Reviu sends an ordinary message to the thread that wrote the guide, otherwise to the one I last sent this workspace's feedback to, otherwise to the workspace's only thread, otherwise to a new thread that first finds and reads the one that did the work. It never writes to a thread that waits for my answer, because the message would become the answer, nor to another agent's helper. A busy thread gets it when it finishes. While it writes, I see what the thread says it is doing and the stops as soon as it has decided them, without leaving Reviu. If Reviu cannot tell whether the request arrived, it says so and lets me look before asking again.
- The first components are code before and after, flow, timeline, database tables with relations, table, images, decision, agent question and tests. Add one only when a real guide needs it.
- Visibility works as in Geld: one switch per kind of file says whether it is hidden, and one global switch says how hidden files go. On, they are set apart: out of the tree, the diff and the counts. Off, they stay in place, folded. The same settings apply to Code and to the guide. By default lockfiles, generated and vendored files are hidden and set apart; tests and agent configuration are shown.
- With *Tests simplificados* on (the default), a test file reads as the list of tests it adds, removes or changes, one row per test that opens to its code, sortable by title or by status. A renamed test shows as one added and one removed. Changes outside any test go in a last row, *Otros cambios*. The first cut reads JS/TS, Rust, Python and Go by their declarations, not with a language parser.
- The guide is a sequence of stops, one per idea, after an overview of the whole change. A stop uses the full width: title and explanation, then a visual summary below, the code before and after, the agent's decisions and the tests. Use size and space for hierarchy, few separators, and short plain sentences. I can keep the list of stops open beside the guide, and Reviu remembers it.
- Show an idea visually when that is easier to read: flows, timelines, database tables and their relations. Include images from the thread when the agent can read them, as copies stored with the guide, so they outlive the thread.
- A guide does not live forever: it is deleted, with its images, a number of days I choose after the workspace is marked reviewed or disappears. New changes stop the countdown. My comments stay.
- State and guides live outside the reviewed repos.

## Open

- Marking a file as seen collapses it, as on GitHub. Built that way; to confirm in use.
