# Working on Reviu

Reviu is a desktop app (Rust host, Luau views on zgx) to review the code agents wrote in a jj workspace or Git worktree and send feedback to a T3 thread.

The code and its tests are the specification; the docs hold what code cannot say: patterns, intent and the reasons behind them. Read `docs/ARCHITECTURE.md` before writing code. Terms: `docs/GLOSSARY.md`. Guide format: `docs/GUIDE-MODEL.md`. Scope: `docs/PRODUCT.md`. Design system and interaction rules: `docs/DESIGN.md`. zgx recipes and traps: `docs/ZGX-PATTERNS.md`. Decisions: `docs/adr/`.

## Rules

- **Hexagonal.** `crates/core` has no IO and no UI. Adapters depend only on `reviu-core`. Only `apps/desktop` names zgx. Every UI decision (rows, selection, what a key or command does, statuses) lives in `reviu-core::app` with a test; a view maps state to elements and turns input into actions.
- **Follow the code's names.** Reuse the existing types and their names. When a doc and the code disagree, the code wins: fix the doc or report it.
- **Copy zgx, never guess it.** The exact source of the pinned revision is in `.refs/zgx` (docs in `.refs/zgx/docs`, examples in `.refs/zgx/crates/*/examples`); Zeron, the reference app, is in `.refs/zeron/apps/zgx`. `.refs` is git-ignored: search it with `rg --no-ignore <pattern> .refs/zgx`. Copy the closest existing pattern and say which file it came from.
- **`docs/DESIGN.md` is the visual contract.** UI copy is Spanish, in the voice of the existing screens. Code, comments and docs are English.
- **The app is read-only** towards the repository it reviews: no command that edits files, moves commits or removes workspaces. `jj` is called with `--color=never` and only with reading subcommands.
- **Record decisions where they belong.** A design correction that applies beyond one screen updates `docs/DESIGN.md` in the same change. A product choice updates `docs/PRODUCT.md`. A choice that is hard to reverse, surprising and a real trade-off gets a short ADR in `docs/adr/`. Subagents report candidates; the lead writes them.
- **The bar for UI work** is Linear: exact geometry, immediate feedback, no flicker.
- Comments say why, not what. Delete dead code; no `todo!()`, no `unwrap()` outside tests.
- Add only the dependencies your brief names; ask in your report for any other.

## Check

```sh
./check.sh        # fmt, clippy -D warnings, tests: must pass before you report
```

Another agent may be building at the same time: wait for the cargo lock and leave the shared `target/` in place.

Before you report, clean up what only you made: stop the apps you launched and delete their devtools files (`$TMPDIR/zgx-inspect-$UID/<pid>*`), delete your own build folders (your `CARGO_TARGET_DIR`, devtools builds), then forget your jj workspace and remove its folder.

## Report

Conclusion first. Then files changed, the output of `./check.sh`, what you did not verify, and anything in the brief or the docs that turned out wrong. Separate what you observed from what you infer.
