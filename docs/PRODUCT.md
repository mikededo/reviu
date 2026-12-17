# Product

Reviu is where I read what an agent changed and decide what feedback to give, before or without a pull request. T3 is where the conversation lives. Reviu does not replace it, and it does not edit code.

The test for every feature: does it help me find the change, understand it, or return feedback with less friction? If not, it stays out.

See [status](STATUS.md) for verification and known limits.

## First cut

1. Launch `reviu` inside a jj workspace, a Git checkout or a linked Git worktree. See the repository's workspaces even without a thread. Prefer jj in colocated repositories.
2. Open one workspace and read its diff: changed-files tree, all files in one scroll, unified or split.
3. Mark files as seen and a workspace as reviewed. Hide a workspace. The state survives a restart.
4. Home, command palette, both themes.

## Review interactions

- Open a project from Home or with `⌘O` using the system folder picker. Switch in the current window to avoid concurrent writers to the same review and preferences. Cancellation or an invalid folder leaves the current project open. Launch on Home both inside and outside a repository. A project is a local repository, not a workspace or a bookmark.
- Keep workspaces with no changes accessible. Explain the empty comparison and offer an option to hide empty workspaces. Loading and failed comparisons are not empty.
- `⌘,` opens settings. The file visibility switches are independent and off by default. Following Geld's categories, distinguish dependency lockfiles from generated code and build output. Never mark hidden paths as reviewed.
- Create, duplicate, edit and delete named themes. Every design token can change: colours, syntax, type, spacing, sizes, radii, shadows and motion. Each theme starts from Zeron Dark or GitHub Light, and System can use a different theme for each appearance. Themes are saved globally, not per project. Importing and exporting themes is outside this feature.
- Show process CPU, resident memory and the most recent diff and syntax timings in the bottom bar. Mark unavailable frame, input and GPU counters explicitly. Once the window settles, process readings must not wake it. Show the latest values when the reader interacts again.
- Highlight syntax in the diff and support local draft comments on files, lines and ranges. A file comment belongs to its path, even when the file is folded or binary. The comments panel previews and sends the whole pending review: drafts grouped by file with their excerpts, guide responses, and a general note stored with the review. Withdrawing an item removes it locally before any send. Keep the current project, its drafts and the note available if a write fails. A project switch or Home reload can finish once the affected review saves successfully. Trying to switch projects or reload Home again retries a failed feedback write without changing its text.
- Choose an existing thread or start a new one from the comments panel. Send exactly what the preview shows. Leave new or edited feedback local if it changed while the send was pending, even when I visit Home before saving an open edit. Clear only what was delivered and show the receipt and thread link in the panel. Renaming a workspace does not let me send again while the same checkout is still sending.
- Show a Guide tab with an honest unavailable state. Do not start a generation job.
- Open the header range to compare two of the latest 100 ancestors or compare against the working copy. Start each visit with the whole task. Keep the chosen base on reload. If a saved review cannot be resolved, explain the problem and keep the last successful comparison visible.
- Detect a local stack from Git branches and worktrees or jj bookmarks and workspaces. Show the current position when at least two levels share a clear line of ancestry. Stack discovery and browsing leave the full task or the last chosen diff in place. Selecting a level suggests its parent as the base. Include local edits for the active level and use fixed commits for other levels. Let the reader change either endpoint before confirming. Remote PR metadata is outside this feature.
- Review the displayed comparison. Marking a historical endpoint reviewed leaves newer work pending. Keep local drafts on the workspace and show outdated anchors when their lines no longer match.
- Expand omitted context above, between and below changed blocks, up to the whole file. Use the same revisions as the displayed comparison in Git and jj. Keep the visible line in place and preserve draft anchors and seen state. Folding a file is a separate action.

## Next

- The Guide tab, and requesting a guide from T3.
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
- Never select a target based on recency. Prefer the last destination for the same checkout if it is still listed, then the only thread known to be in this checkout. A list that predates a new thread must not redirect the next send. Otherwise I choose. If there is no suitable thread, choose *Nuevo hilo* to start one.
- If the delivery check finds a thread waiting for my answer, it blocks the send. T3 can still take the message as an answer if a question arrives between the check and the send. Reviu says so and keeps my feedback. If delivery cannot be confirmed, Reviu also keeps the feedback and asks me to check the thread before sending again.
- State and guides live outside the reviewed repos.

## Open

- Marking a file as seen collapses it, as on GitHub. Built that way; to confirm in use.
- Whether `Ok` on a guide decision is sent as feedback. Proposal: yes.
- The guide's sections, after comparing with the guides my teammates use.
