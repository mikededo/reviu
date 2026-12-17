# Review workflow status

Updated 2026-12-16. This page records what each check established, where it ran and which problems remain.

## Open

- [ ] **Physical scrolling (DI-07).** Check trackpad inertia, rapid reversals, expanded context and presented frames on a physical display. The [automated round trip](#diff-scrolling-di-10) covers synthetic input.
- [ ] **Resume from Home (DI-12).** The reported freeze did not recur in 20 offscreen opens. Check focus with two visible project windows.
- [ ] **Native UI and motion.** Compare entry, exit and reversal side by side with the reference app. Check menu motion, native focus, font weights, live system appearance changes and selection and copy across wrapped lines.
- [ ] **Performance (IN-09).** Check the release build on a physical display. The pinned renderer exposes no passive application counters for presented frames, missed presents, input-to-display latency or GPU use.

## Automatic refresh (IT-06)

[Desktop tests](../apps/desktop/src/host/tests/refresh.rs) run the timer with a virtual clock against temporary Git and jj repositories. The first pass finds an uncommitted file and a second workspace. A second read keeps the same diff request. Removing the active workspace returns to Home. A failed-write fixture checks that the only copy of a draft stays available while a new workspace appears. The bundled composer tests check that an unfinished comment remains accessible after removal, that cancelling releases the workspace, and that saving against the original revision resumes automatic reads.

[Core tests](../crates/core/tests/state_update/refresh.rs) cover fixed and live endpoints, stale replies, stack retries, recovery after a rename, reuse of a workspace name at a new path and rotating Home reads. The name reuse test also checks that a successful read of the saved review clears a transient read error. A desktop test checks the reading position again when a new patch replaces the cached view after reopening. Passive reads of inactive jj workspaces see recorded changes. Open a workspace to include edits that jj has yet to snapshot. The polling cost on large repositories has not been measured.

Offscreen runs of the installed release used isolated Git and jj repositories. The Git setup trace recorded reads in the newly added worktree on the next pass. The jj log recorded reads in the newly added workspace with `--ignore-working-copy`. Neither run needed a manual reload. Visible rendering remains unchecked.

## Native offscreen checks

A temporary macOS debug build of `722a9aa` enabled the zgx inspector and used `ZGX_OFFSCREEN=1`, isolated settings and synthetic events. Snapshots came from the app renderer. These windows never took desktop focus.

- **Resume.** Opened 35 Rust files with 14,000 added lines ten times per backend via *Continuar revisión*. Git ran at 760 × 500 and jj at 1490 × 900. All 20 opens reached the diff. In both runs, a comment on lines 1–3 kept its text and input focus after Guide → Code. The composer actions and comments panel fit at both widths. Before DI-04, scrolling to the end showed `mod_34.rs` above the code while the tree still started at `mod_00.rs`.
- **Appearance.** At 760 × 500, checked Home card hover, the palette, Settings, compact controls and the file header in light and dark. Toggled the compact switch and opened and closed comments with reduced motion on and off. Escape shortly after opening Settings left it closed in all four combinations. These checks cover final states, not perceived animation timing.

### Reading position and file tree (DI-04, DI-10)

Repeated the 35-file fixture after the fix with the same offscreen setup. In Git at 760 × 500, the pinned header and the tree agreed at an intermediate file, at `mod_34.rs` and back at `mod_00.rs` in unified and split views. The same check passed in jj at 1490 × 900 in unified view. A rapid reversal followed by a jump to the end previously left unmounted rows in the visibility map. The diff now ignores their delayed visibility callbacks.

The [host tests](../apps/desktop/src/host/tests.rs) check multi-selection, filter focus and revealing the current file after clearing a filter. They also focus a tree row, scroll to a distant file and verify that the row keeps focus until the user returns to the filter.

## Checked on macOS

| Surface | Evidence | Limits |
| --- | --- | --- |
| Home button hover (IN-01) | Repeated 50 pointer moves between Abrir proyecto… and Buscar workspace with five Git workspaces on Retina at 2560 × 1410 points. Before the fix, 547 of 661 main-thread samples were in canvas rasterization. With the glow and diff sharing one canvas, that fell to 0 of 649 in dark mode and 0 of 610 in light mode. | Synthetic pointer input and sampled stacks. These counts do not measure display latency. |
| Home backdrop | The installed app previously showed only the glow at 2560 × 1410 points on Retina. After moving the fade into each canvas brush, the diff is visible at that size in dark and light Git sessions and outside a repo in dark mode. Switched light → dark → light with Home open. Also checked the development window at 1100 × 720. | Light mode used isolated preferences. No full pixel comparison across all screen sizes. |
| Fonts | Core Text resolves the installed family `JetBrainsMono Nerd Font Mono` to `JetBrainsMonoNFM-Regular`. The uninstalled name `JetBrains Mono` fell back to Helvetica on this Mac. The scene tests below check the actual family requests, including the two totals that previously requested generic monospace. | Fonts come from the system. We have not verified every control or a machine without these families. |
| Installed settings (IN-06) | Opened Home, Settings and the command palette with the rebuilt executable. Switched from system light to dark, selected split view, enabled compact controls and all three visibility filters. After relaunch, both the dialog and the saved settings showed all six choices. | Isolated preferences and synthetic input at 2560 × 1410 points. Live system appearance changes remain unchecked. |
| Review workflow | Earlier installed-build checks covered opening a workspace from Home, Rust highlighting, expanding all three gaps in a 28-line file, opening a comment on lines 11–14, switching themes and layouts, toggling compact controls and dismissing Settings via the backdrop. | Simulated mouse events and isolated preferences. These checks established navigation and individual interactions only. |

## Automated checks

`./check.sh` passed formatting, Clippy with warnings denied and 484 tests. `zgx lint` reported zero errors and zero warnings across 33 UI files. `zgx check` did not run: `luau-lsp` is not on `PATH`. The previous type check, with luau-lsp 1.70.1, had been clean.

| Interaction | What to check | Regression tests |
| --- | --- | --- |
| Settings and command palette | The whole dialog fades and scales in and out in 100 ms. Escape and backdrop clicks finish the exit before unmount. Settings switches have equal insets. Theme and layout options have fully rounded ends. Arrow keys update and save the choice. | [Settings](../apps/desktop/src/host/tests/settings.rs), [palette](../apps/desktop/src/host/tests/palette.rs) |
| Home | Start inside a repository or return via Inicio. Outside a repository, Home offers Abrir proyecto… and ⌘O. | [Launch](../apps/desktop/src/host/tests.rs), [navigation](../apps/desktop/src/host/tests/syntax.rs) |
| Home button hover | The shared raised button uses a premultiplied color tween. Check composited intermediate frames on entry, exit and reversal in both themes and immediate feedback with reduced motion. | [Hover regression](../apps/desktop/src/host/tests/palette.rs) |
| Home backdrop | A wide scene paints the diff with radial brushes fading to transparent. The full canvas needs no mask layer. At 760 × 500 the backdrop stays aligned with the viewport when the cards scroll. | [Wide canvas](../apps/desktop/src/host/tests.rs) |
| Typography | Home title and summary prose request Inter Variable. Project names, signed totals and highlighted Rust spans in both layouts request JetBrainsMono Nerd Font Mono. | [Home](../apps/desktop/src/host/tests.rs), [diff](../apps/desktop/src/host/tests/syntax.rs) |
| Syntax highlighting | Rust and TSX tokens have distinct colors in unified and split views. Software renders at 1490 × 900 show a colored TSX declaration after a closing tag whose opener falls outside the diff. Tests also cover JSX and TSX keywords on both sides of a change and attribute highlighting when a self-closing tag starts above the hunk. Unsupported, binary and oversized inputs fall back to plain text. Resolved lines keep their text nodes when another highlight finishes. | [Rendered colors](../apps/desktop/src/host/tests/syntax.rs), [fallbacks](../apps/desktop/src/syntax.rs) |
| File context | Expand before a hunk, between hunks or to EOF. Read the base version even after new local edits. Check the preceding line stays fixed when opening a visible gap. Scroll into a wrapped line during an 80-line expansion and check the same vertical position in both layouts and after returning from Guide. Keep anchors, numbering, navigation and seen state. Read literal jj paths containing fileset operators, quotes and backslashes. When the tail control disappears, the first revealed line takes its place in both layouts. | [Core](../crates/core/tests/drafts.rs), [Git](../crates/git/tests/vcs.rs), [jj](../crates/jj/tests/vcs.rs), [reading position](../apps/desktop/src/host/tests.rs), [both layouts](../apps/desktop/src/host/tests/comments.rs) |
| Split copy | Select code forward or backward on either side. Preserve blank lines, skip missing cells and keep both columns on Select All. Scroll one or both ends of a 141-row selection out of view and check empty endpoint cuts independently. | [Clipboard tests](../apps/desktop/src/host/tests/comments.rs) |
| Seen checkbox | Both header layouts and the tree use the same 14 pt checkbox. Regular and pinned actions fit at 760 × 500. Toggle with click or Space without moving the file name. Block changes for unreadable reviews. | [Interactions](../apps/desktop/src/host/tests/comments.rs) |
| Local comments | Save a whole-file comment from normal and compact headers and edit or delete it from the panel. Check the tree indicator. Use either number column or the sign in a unified change. Drag up or down within the same side and hunk. Clear the preview on exit and invalidate it on layout changes. Edit a saved draft in Guide and recover unfinished text in Code. Shift-click also extends a selection. Save, edit and delete drafts. Keep active compositions when another edit is requested. Trim Unicode spaces consistently on save. | [Comments](../apps/desktop/src/host/tests/comments.rs), [anchors](../crates/core/tests/drafts.rs) |
| Review preview (CO-05) | Group drafts by file, show the anchored excerpt, comments on the guide and a general note, and build the message that would be sent. Withdraw a comment on the guide without dropping the other drafts or the note. Keep the note across Home, a failed save and a reload that returns the previous copy. The headless panel shows the message, saves the note and withdraws a comment. Sending to T3 is not part of this check. | [Preview](../crates/core/tests/drafts.rs), [panel](../apps/desktop/src/host/tests/comments.rs) |
| Workspace continuity | Switch back with the filter and scroll position intact. After narrowing the window and scrolling inside the final wrapped line, returning from Guide restores the same position. Reject Home reloads before reading stale data after a failed feedback write. Keep the current project until a recovery save succeeds. Do not retain the old diff or selection when a workspace name points to a different checkout. Drain queued writes at shutdown. | [Navigation](../apps/desktop/src/host/tests.rs), [reload](../apps/desktop/src/host/reload_tests.rs), [projects](../apps/desktop/src/host/project_tests.rs), [shutdown](../apps/desktop/src/host/shutdown_tests.rs) |
| Comparisons | Choose a range, the last review or the full task. Keep task selection, reject superseded loads and preserve workspace drafts. Changing the base alone invalidates guide freshness and pending context. | [Picker](../apps/desktop/src/host/tests.rs), [core](../crates/core/tests/state_update.rs), [anchors](../crates/core/tests/drafts.rs) |
| Local stacks | Check the middle of a stack, aliases, forks, detached worktrees and empty jj workspaces. Cancel a suggestion, then confirm a descendant, the working copy and the base at 760 × 500. | [Stack rules](../crates/core/tests/stack.rs), [Git](../crates/git/tests/vcs.rs), [jj](../crates/jj/tests/vcs.rs), [header](../apps/desktop/src/host/tests.rs) |
| Guide data | Parse the example, reject unknown fields, validate every reference, stop and component, and report all the problems of a draft at once. Save the guide with copies of its images and keep the previous one on failure. | [Format](../crates/core/tests/guide.rs), [writing](../crates/core/tests/guide_author.rs), [storage](../crates/store/tests/store.rs) |
| Guide reading | Walk the stops and mark them read without marking files seen. Open the strip of stops with the pointer and the keyboard without moving the guide. Comment on text and lines, keep unfinished text across stops and tabs, open folded code, and stay inside the panel when narrow. Keep a stop read when only its prose changes. Show the update row on a stale guide. | [State](../crates/core/tests/guide_state.rs), [desktop](../apps/desktop/src/host/tests/guide.rs) |
| Guide request and expiry | Request with one click: the guide's author, the workspace's only thread or a new one, never one that waits for the user. A second click or a retried save does not send again. Clear the request when a new guide loads. Store rules per repository and in general. Delete a finished guide after the chosen days, only after checking its head and review again, and never on a failed read. A fake `t3` stands in for the real one: no check sends a real message. | [State](../crates/core/tests/guide_state.rs), [rules](../crates/core/tests/guide_rules.rs), [T3 adapter](../crates/t3/tests/threads.rs), [settings](../apps/desktop/src/host/tests/settings.rs) |

## Known limits

- Stack discovery uses local Git branches and worktree tips or local jj bookmarks and workspaces. It stops at forks and hides the indicator on a merge in the active ancestry or when the graph query exceeds 4096 commits. Other levels use committed snapshots. Only the active workspace can include uncommitted edits. The popover has been checked with a headless raster at 760, 1100 and 1490 pt. Native keyboard focus and motion still need a manual check.

- The comments panel discovers thread candidates and sends the pending review to an existing or new thread. [Headless tests](../apps/desktop/src/host/tests/feedback.rs) cover keyboard selection and sending, saving an open edit after delivery while on Home, switching projects, and shutdown. [Core tests](../crates/core/tests/state_effects/feedback.rs) cover stale candidates and a rename during delivery. [Fake CLI tests](../crates/t3/tests/threads.rs) cover replies taken as answers and missing acknowledgements. T3 can still take the message as an answer between the pre-check and send; Reviu reports that outcome and keeps the drafts. Earlier raster checks covered the picker, warnings, sending, retry and receipt in both themes, including a 760 × 500 viewport. No live thread was used. Sidebar and header thread status remain open. See [product scope](PRODUCT.md#next).
- A guide request has not been sent to a real T3 thread yet.
- A patch with three trailing context lines can already end at EOF. Until the first expansion reads the base file, the tail control may be visible without a count. An empty tail disappears on that read.
- A comment range stays on one side of a single hunk. A draft attached to an expanded line is visible inline again after revealing that line in a new session.

## Offscreen layout checks

At 760, 1100 and 1490 pt, software renders covered the Home backdrop, unreviewed branch color, Settings options, stack connectors and initial command palette cutoff. At 760 × 500, the focused seen checkbox ended 12 pt before the right edge in regular mode and 36 pt before it in compact mode. The repository name `reviu` fit, and the gap between FPS and frame time measured 9 pt. A test clipboard captured partial text and wrapped Unicode code on both sides. These checks do not establish native selection highlights, trackpad feel or animation pacing.

## Installed builds

Release executables include the UI from the same build. The previous installation could load new views from disk while running an older Rust host. Check the executable returned by `command -v reviu` when the installed app differs from development. Reopen Reviu after replacing the executable.

`scripts/install-app.sh` installs `Reviu.app` and a launcher at `~/.cargo/bin/reviu`. A Swift probe bundle confirmed the launcher's approach: run through a script that execs the bundled binary, AppKit finds the bundle, its identifier and icon, and the terminal's directory is kept; through a symlink it finds none. The installed bundle passed `codesign -v --strict` and `plutil -lint`. The Dock icon with the real app running is not yet checked by eye.

## Comment selection (CO-01)

A temporary headless test dragged through 30 lines and back three times in a 2,500-line Rust diff at 1800 × 1000 points. With a frame after each of 180 pointer moves, zgx recorded 66,107 calls into scripts before the change and 11,759 after. The starting line stayed highlighted on reversal. A separate 180-step scroll in the same debug test used 7,006 calls before and 7,724 after. Keep trackpad smoothness open.

Software renders at 1100 × 720 points covered square file row highlights and the centered dark layout tooltip in both themes. The filter fills the same 36 pt height as the file header. Renders in both themes showed the bottom divider aligned with the header and the caret visible on focus without a background change. Earlier renders covered the borderless editor and empty results in dark mode and the Guide and comments panel in light mode. Native font rendering, display latency and animation timing still need checking.

## Performance bar (IN-09)

In the native offscreen build at 1100 × 720, ran four trials with sampling off, on, on and off. Each trial included 4.5 seconds idle followed by 90 synthetic scroll events at 50 ms intervals. With sampling off, the inspector recorded zero active idle frames and the process used 0.01 CPU seconds in each idle interval. With sampling on, it recorded one or two active idle frames and 0.03–0.04 CPU seconds. Median frame work during scrolling was 3.85 and 4.58 ms with sampling off, 4.46 and 4.41 ms with it on. The ranges overlap. Two runs per setting cannot isolate a scrolling penalty.

A temporary debug test scrolled 200 lines in an 1100 × 720 headless window for eight batches of 50 steps. The list kept its identity. Mean time per step was 1.18 ms with fixed readings and 1.24 ms when publishing CPU and memory on every step. The ranges overlapped. Eight process reads took 6.71 ms each on average. Production reads run off the UI thread every two seconds. This test exercises updates under load. It does not measure display cadence, input latency or idle power.

## Diff scrolling (DI-10)

Before the fix, in a fresh native offscreen Git review at 760 × 500, keep the sidebar open and use unified layout with 400 added lines per file, each like `pub fn item_0(x: u32) -> u32 { x + 0 }`. Scroll the diff 12 times by +880 pt and 12 times by −880 pt, about 115 ms apart. The first return showed line 51 partially under the pinned header. Scroll fully to the top and repeat over the same rows. Both repeats returned to line 1. A separate fresh run with 240 steps of 44 pt each way also returned to line 1. The large-step failure did not occur at 1490 × 900 with unwrapped lines.

The pinned zgx version defers overscan to spare time when list prefetching is enabled. A fast scroll can cross unmeasured rows before that work runs. The measured diff now builds 36 rows beyond each edge with the viewport. The margin covers the tested 880 pt step even when short rows precede the first wrapped line at minimum window height. Larger jumps can still cross unmeasured rows. After a resize, it reads the first visible row’s inset after the list adjusts its offset. The [regression test](../apps/desktop/src/host/tests.rs) allows spare time only at the turnaround. It failed with 32 deferred rows and passed in both layouts with the synchronous margin.

The native round trip returned the third line to exactly y = 189 pt in Git in both layouts at 115 ms intervals, in unified view at 25 ms intervals and in jj at 115 ms intervals. Headless checks also cover 41 short lines followed by wrapped lines.

There is a cost to moving measurement onto the current frame. In an offscreen debug build, alternate the default list settings and the synchronous margin in A/B/B/A order with 45 steps of +76 pt and 45 of −76 pt at 28 ms intervals. At 760 × 500 the inspector measured 2.32–2.34 ms median frame work with defaults and 4.68–4.82 ms with the margin. At 1490 × 900 it measured 3.02–3.18 ms and 7.03–7.48 ms respectively. These samples exclude spare work and cannot establish displayed cadence. Measure release performance on a physical display under DI-07.

### Earlier release measurements

A temporary release-mode zgx test scrolled 14,000 added Rust lines in an 1800 × 1000 point viewport. Each run used 180 steps at +8, +76 and −65 points in each layout, with spare work enabled. We alternated three runs of the previous and updated builds. The measurements below exclude spare work, GPU presentation and input latency.

- In a single file, peak row requests during a unified frame fell from 256 to 54–58. The slowest frame in each run took 5.88–6.53 ms before and 1.50–2.33 ms after. Some work moved to later frames as rows approached the viewport. The median of the three 95th percentiles at +76 points rose from 0.064 to 0.178 ms.
- Across 350 files at +76 points, the median of those 95th percentiles fell from 0.816 to 0.269 ms in unified view. Split view was similar at 0.205 and 0.208 ms. Its peak row requests fell from 17 to 5.

These results measure CPU work in a headless test. Trackpad feel and displayed frame rate remain open.
