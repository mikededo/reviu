# Status

What is still unchecked and what Reviu knowingly does not do. How a check was done lives in its test or in git history, not here.

## Not yet checked by hand

- **Physical scrolling.** Trackpad inertia, rapid reversals and expanded context on a physical display. Synthetic input is covered by host tests.
- **Resume from Home.** A reported freeze did not recur in 20 offscreen opens. Check focus with two visible project windows.
- **Native motion.** Compare dialog entry, exit and reversal; menu motion, native focus, font weights, live appearance changes, and selection and copy across wrapped lines.
- **Opening from the CLI.** Native window activation and an installed CLI round trip.
- **Real threads.** Neither feedback nor a guide request has been sent to a real T3 thread; tests use a fake `t3`.
- **Large repositories.** The cost of the background pass has not been measured.
- **Installed app.** The Dock icon with the app running.
- **Theme picker.** The grid of previews has been seen offscreen only. Reaching a card's actions with the keyboard alone, VoiceOver, and a long theme name at the minimum width are untried.
- **File viewer wrap and scroll.** We reproduced a [geometry race](ZGX-PATTERNS.md) in `wrapped_and_unwrapped_lines_follow_the_wrap_setting`, which now waits for the syntax reply before measuring. The original panic was not recorded, so we cannot prove it was the same failure. Two other viewer tests and nine diff tests still call `TestApp::bounds` on code text while highlighting may be pending.
- **Names in the diff.** Pointing, going back and the list of uses have been driven offscreen only. Holding `⌘` with a real pointer and VoiceOver are untried.

## Next

- Reach set-apart files without changing settings, as Geld's «N archivos ocultos · Mostrar» row does.
- Custom themes as files in `~/.reviu/themes/`, next to the config.
- The pull request’s conversation in its dialog, with each comment linked to its line in the diff.
- Thread state in the header: whether the agent is working, with a link to the thread.

## Known limits

- Stack discovery uses local Git branches and worktree tips, or local jj bookmarks and workspaces. It stops at forks and hides the indicator on a merge in the active ancestry or when the graph query exceeds 4096 commits. Only the active workspace includes uncommitted edits.
- T3 can take a message as an answer if the thread starts waiting between Reviu's check and the send. Reviu reports it and keeps the drafts.
- Logging out, restarting or shutting down the Mac closes Reviu without asking about unsaved text: zgx never holds the end of a session.
- If a workspace is removed while its review is unreadable and a sent comment waits to be recorded, Reviu cannot record it, and warns before closing or changing project.
- Until the first context expansion reads the base file, the tail control may show without a count.
- A comment range stays on one side of a single hunk.
- In the light theme tertiary text reaches 4.5:1 on resting surfaces only. Over a hover or pressed fill it falls to between 3.9:1 and 4.4:1; secondary text stays above 4.9:1 on every fill.
- The contrast of the included themes other than Zeron Dark and GitHub Light has not been measured. Tests check the find wash and the captions of moved lines in all of them. Reviu Dark and Reviu Light, the default ones, also had their text measured on resting surfaces and over the accent and note fills.
- In Reviu Light a find match other than the current one shows on an unchanged line by its underline alone. The surface is white, and no wash that keeps the syntax legible differs from it.
- A hand-edited settings file can give two cards of the theme picker the same key: two custom themes under one id, or a custom theme whose id is `base-dark` or `base-light`. What the picker does then is untested.
- A hand-edited settings file can give a custom theme of one appearance the id of the other's default theme, `reviu-dark` or `reviu-light`. That appearance then has no default theme to offer, and wears its base theme until the reader picks one.
- A note typed in the last 600 ms before another project finishes loading is lost.
- Inactive jj workspaces show only recorded changes; opening one snapshots it.
- A refresh waits up to 30 s for another jj command to release the working copy, then reports it and tries again on the next refresh. jj-lib's own lock has no deadline, so a command that takes the lock between Reviu's wait and jj-lib's is waited for without limit.
- The refresh watcher reads ignore rules inside the checkout only. A path ignored only by a linked worktree's `info/exclude` or Git's global excludes file still wakes the watcher; the minimum pause limits how often that triggers a refresh.
- `./check.sh` fails on a known vulnerability in the locked dependencies and needs `cargo-audit` installed. It does not report advisories that only call a crate unmaintained or unsound (`.cargo/audit.toml`); today those are `heapless`, `lru`, `bincode`, `ttf-parser` and three `zbus` crates, none a direct dependency.
- The check ignores one vulnerability, RUSTSEC-2026-0724 in `zbus`: only accesskit's Linux adapter uses it, and macOS builds do not compile it. Remove the exception from `.cargo/audit.toml` when zgx moves to an accesskit that accepts `zbus` 6.9.0.
- A definition is certain only when the code proves it: a local, a relative import, or a declaration of the same file. Members, package imports, path aliases, and Rust, Swift and Luau across files match by name and say so.
- In a Git checkout, a question about names reads files with local changes as they are on disk then. If they changed after the diff loaded, a line can be off until the refresh. Files stored in another encoding are not searched.

- The pull request button follows the branch the workspace is on, not the stack level being compared. Pull requests from forks, and jj repositories without a colocated Git one, show no button ([ADR 0016](adr/0016-read-pull-requests-through-gh.md)).
- A pull request opened while its workspace is on screen shows after leaving the workspace and coming back.
- Images in a pull request’s description show only their alternative text. A pull request with more than 100 checks counts the first 100, which is what `gh` gives. A branch name shared with 30 newer pull requests from forks hides the repository’s own, the same limit as `gh pr view`.

## Installed builds

Downloaded releases are signed ad hoc, not notarized, for Apple silicon only, and never check for updates: `release.yml` builds them without a source stamp. The update path builds from `main` and needs Rust. After a successful install it tries to delete its Cargo output, which otherwise grows with every update, so the next one usually compiles from scratch. A failed install keeps it for the retry.

`scripts/install-app.sh` installs `Reviu.app` and a launcher at `~/.cargo/bin/reviu` that execs the bundled binary, so AppKit finds the bundle and the terminal's directory is kept. A release build includes its views, so reopen Reviu after replacing it. When the installed app behaves differently from development, check which executable `command -v reviu` returns.
