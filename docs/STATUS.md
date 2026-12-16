# Review workflow status

Updated 2026-12-16. [Product](PRODUCT.md) defines scope and [Design](DESIGN.md) defines interaction details. The checks below exercise the zgx scene and the Rust host. Native visual checks are tracked separately.

## Open

- [ ] **Native verification.** Compare entry and exit with the reference app side by side. Check trackpad gestures in a longer review.
- [ ] **Guide and feedback.** Guide generation, sending drafts to T3 and live thread status remain open. The Guide tab shows an unavailable state.

## Checked on macOS

Launched the installed executable in an empty directory and in a temporary Git repository. Verified Home, Rust highlighting, expanding all three gaps in a 28-line file, opening a comment on lines 11–14, switching themes and layouts, toggling compact controls and dismissing Settings via the backdrop. These checks used simulated mouse events and isolated preferences.

## Covered by automated tests

| Interaction | What to check | Regression tests |
| --- | --- | --- |
| Settings and command palette | The whole dialog fades and scales in and out in 100 ms. Escape and backdrop clicks finish the exit before unmount. Settings switches have equal insets. | [Settings](../apps/desktop/src/host/tests/settings.rs), [palette](../apps/desktop/src/host/tests/palette.rs) |
| Home | Start inside a repository or return via Inicio. Outside a repository, Home offers Abrir proyecto… and ⌘O. | [Launch](../apps/desktop/src/host/tests.rs), [navigation](../apps/desktop/src/host/tests/syntax.rs) |
| Syntax highlighting | Rust tokens have distinct colors in unified and split views. Unsupported, binary and oversized inputs fall back to plain text. | [Rendered colors](../apps/desktop/src/host/tests/syntax.rs), [fallbacks](../apps/desktop/src/syntax.rs) |
| File context | Expand before a hunk, between hunks or to EOF. Read the base version even after new local edits. Keep anchors, numbering, navigation and seen state. | [Core](../crates/core/tests/drafts.rs), [Git](../crates/git/tests/vcs.rs), [jj](../crates/jj/tests/vcs.rs), [both layouts](../apps/desktop/src/host/tests/comments.rs) |
| Local comments | Click a line number or drag up or down within the same side and hunk. Shift-click also extends a selection. Save, edit and delete drafts. | [Comments](../apps/desktop/src/host/tests/comments.rs), [anchors](../crates/core/tests/drafts.rs) |

## Known limits

- A patch with three trailing context lines can already end at EOF. Until the first expansion reads the base file, the tail control may be visible without a count. An empty tail disappears on that read.
- A comment range stays on one side of a single hunk. A draft attached to an expanded line is visible inline again after revealing that line in a new session.

## Installed builds

Release executables include the UI from the same build. The previous installation could load new views from disk while running an older Rust host. Check the executable returned by `command -v reviu` when the installed app differs from development. Reopen Reviu after replacing the executable.
