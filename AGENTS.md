# Working on Reviu

Reviu is a desktop app (Rust, zgx) to review the code agents wrote in a jj workspace and send feedback to a T3 thread. Read `docs/ARCHITECTURE.md` before writing code. Terms: `docs/GLOSSARY.md`. Guide format: `docs/GUIDE-MODEL.md`. Scope: `docs/PRODUCT.md`. Look and interaction rules: `docs/DESIGN.md`. zgx patterns for this app: `docs/ZGX-PATTERNS.md` (when it exists).

## Rules

- **Hexagonal.** `crates/core` has no IO and no UI. Adapters depend only on `reviu-core`. Only `apps/desktop` names zgx. Every UI decision (rows, selection, commands, statuses) lives in `reviu-core::app` with a test; a zgx view only maps state to elements and forwards events.
- **Types come from `docs/ARCHITECTURE.md` and `docs/GUIDE-MODEL.md`.** Use those names and fields. If one is wrong or missing, stop and report it; do not invent a variant.
- **Never guess a zgx API.** The exact source of the pinned revision is in `.refs/zgx` (docs in `.refs/zgx/docs`, components in `.refs/zgx/crates/zgx-components/src`, examples in `.refs/zgx/crates/*/examples`). Zeron, the reference app, is in `.refs/zeron/apps/zgx/src`. `.refs` is git-ignored: search it with `rg --no-ignore <pattern> .refs/zgx`. Copy the closest existing pattern and say which file it came from.
- **The mockup is the visual contract**: `mockups/reviu-mockup.html`. Never edit it. UI copy is Spanish, taken from the mockup. Code, comments and docs are English.
- **Reviu is read-only** towards the reviewed repo: no command that edits files, moves commits or removes workspaces. `jj` is called with `--color=never` and never with a mutating subcommand.
- **Record decisions where they belong.** A design correction updates `docs/DESIGN.md` in the same change. A product choice updates `docs/PRODUCT.md`. A choice that is hard to reverse, surprising and a real trade-off gets a short ADR in `docs/adr/`. Subagents report candidates; the lead writes them.
- **The bar for UI work** is in `docs/DESIGN.md`: exact against the mockup, interactions at the level of Linear.
- Comments say why, not what. No dead code, no `todo!()`, no `unwrap()` outside tests.
- Do not add dependencies beyond the ones your brief names; ask in your report instead.

## Check

```sh
./check.sh        # fmt, clippy -D warnings, tests: must pass before you report
```

Another agent may be building at the same time: wait for the cargo lock, never delete `target/`.

Before you report, clean up what only you made: stop the apps you launched and delete their devtools files (`$TMPDIR/zgx-inspect-$UID/<pid>*`), delete your extra build folders (a separate `CARGO_TARGET_DIR`, devtools builds), then forget your jj workspace and remove its folder.

## Report

Conclusion first. Then files changed, the output of `./check.sh`, what you did not verify, and anything in the brief or the docs that turned out wrong. Separate what you observed from what you infer.
