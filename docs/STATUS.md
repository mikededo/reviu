# Status

What is still unchecked and what Reviu knowingly does not do. How a check was done lives in its test or in git history, not here.

## Not yet checked by hand

- **Physical scrolling.** Trackpad inertia, rapid reversals and expanded context on a physical display. Synthetic input is covered by host tests.
- **Resume from Home.** A reported freeze did not recur in 20 offscreen opens. Check focus with two visible project windows.
- **Native motion.** Compare dialog entry, exit and reversal side by side with the reference app; menu motion, native focus, font weights, live appearance changes, and selection and copy across wrapped lines.
- **Opening from the CLI.** Native window activation and an installed CLI round trip.
- **Real threads.** Neither feedback nor a guide request has been sent to a real T3 thread; tests use a fake `t3`.
- **Large repositories.** The cost of the background pass has not been measured.
- **Installed app.** The Dock icon with the app running.
- **Intermittent host tests.** A save-ordering test and `a_sidebar_switch_reads_the_clicked_task_with_the_target_vcs_before_the_listing` have each failed once in a full `./check.sh` and passed alone and on the rerun. The cause is not found; suspect timing in the host harness.

## Next

- Reach set-apart files without changing settings, as Geld's «N archivos ocultos · Mostrar» row does.
- Custom themes as files in `~/.reviu/themes/`, next to the config.
- Thread state in the header: whether the agent is working, links to the issue and the pull request.

## Known limits

- Stack discovery uses local Git branches and worktree tips, or local jj bookmarks and workspaces. It stops at forks and hides the indicator on a merge in the active ancestry or when the graph query exceeds 4096 commits. Only the active workspace includes uncommitted edits.
- T3 can take a message as an answer if the thread starts waiting between Reviu's check and the send. Reviu reports it and keeps the drafts.
- Until the first context expansion reads the base file, the tail control may show without a count.
- A comment range stays on one side of a single hunk.
- Inactive jj workspaces show only recorded changes; opening one snapshots it.

## Installed builds

`scripts/install-app.sh` installs `Reviu.app` and a launcher at `~/.cargo/bin/reviu` that execs the bundled binary, so AppKit finds the bundle and the terminal's directory is kept. A release build includes its views, so reopen Reviu after replacing it. When the installed app behaves differently from development, check which executable `command -v reviu` returns.
