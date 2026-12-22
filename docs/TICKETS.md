# Tickets

Tickets are the [issues of this repository](https://github.com/mikededo/reviu/issues), written in Spanish. [ghfs](https://github.com/antfu/ghfs) mirrors the open ones as files in `.ghfs/`, which is git-ignored. Each workspace has its own mirror, so run `ghfs sync` before reading it.

The state is a label, and each ticket also has one label for its area:

| State | On the issue |
| --- | --- |
| To define | `Por definir` |
| To do | open, without a state label |
| In progress | `En curso` |
| Done, still to be checked by hand | `Por verificar` |
| Done | closed |

- **Find:** `.ghfs/issues.md` lists every open ticket with its labels. Closed ones are only on GitHub: `gh issue list --state closed`.
- **Move or edit:** change `labels`, `state` or `title` in the frontmatter of `.ghfs/issues/<number>-*.md`, preview with `ghfs execute`, then apply with `ghfs execute --run --non-interactive`. Edits stay local until that last command. `.ghfs/execute.md` takes one command per line for changes to several tickets.
- **Edit the description:** `gh issue edit <number> --body-file <file>`, then `ghfs sync --full`. ghfs only reads frontmatter from the mirror and would drop an edit to the text.
- **Create:** `gh issue create --title <title> --body-file <file> --label <area>`, then `ghfs sync --full`. ghfs cannot create issues.

After a change made with `gh`, use `--full` and check that the mirror has it. GitHub can take a few seconds to list the change; a sync in that gap misses it, and later plain syncs skip it too.

Install it with `bun add -g @ghfs/cli`. It uses the login of `gh`.

The first 112 issues come from the old board. Each one ends with its former ID, such as `IT-03`, which older notes and commits still use: `gh issue list --state all --search "IT-03"`.
