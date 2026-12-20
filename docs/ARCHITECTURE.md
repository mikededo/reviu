# Architecture

Reviu is a desktop app to review what an agent changed in a jj workspace or Git worktree, before or without a pull request. It reads code and sends feedback to a T3 thread. It never edits code, moves commits or removes workspaces.

This page explains the shape of the app and the patterns every change follows. It does not list types or functions: the code and its tests are the specification. Terms are in [GLOSSARY.md](GLOSSARY.md), the guide format in [GUIDE-MODEL.md](GUIDE-MODEL.md), the look in [DESIGN.md](DESIGN.md), zgx recipes in [ZGX-PATTERNS.md](ZGX-PATTERNS.md) and decisions that are hard to reverse in [adr/](adr/).

## Hexagon

```
crates/core      reviu-core      domain, ports and use cases. No IO, no UI, no async runtime.
crates/jj        reviu-jj        the `jj` CLI behind the `Vcs` port.
crates/git       reviu-git       a read-only `git` CLI behind the same port.
crates/store     reviu-store     files behind the review, guide, settings and config stores.
crates/t3        reviu-t3        the `t3` and `lim` CLIs behind `Threads`.
apps/desktop     reviu-desktop   the window, the `reviu` binary and its `reviu guide` commands. Composition root.
```

The dependency rule, checked by the crate graph:

- `reviu-core` depends on no crate of this workspace and on nothing that does IO or draws.
- Adapters depend on `reviu-core` only: never on each other, never on zgx.
- `reviu-desktop` is the only crate that names zgx or a concrete adapter.

Inside `reviu-core`, `domain/` is pure data and rules, `ports/` the traits the outside world implements, and `app/` the state machine and everything the UI shows. A type a port names lives in `domain/`, because ports never depend on `app/`.

## Core decides, views draw

Every decision the UI makes lives in `reviu-core::app` with a test that needs no window: which rows a diff has, which file is current, what a key or a command does, what status a workspace shows, where the reading position lands after a change ([ADR 0002](adr/0002-ui-decisions-live-in-core.md)). A view that computes something from domain data is a defect, even when it would be shorter.

The views are Luau modules under `apps/desktop/ui`, hosted by zgx ([ADR 0005](adr/0005-luau-views-on-zgx.md)). They map the published model to elements and turn input into actions. A key press is input like a click: the view maps the key to an action, and core decides what that action does. Views own only local interaction state (focus, hover, scroll offsets, an open popover) and never call a port or load code from the reviewed workspace.

## The loop

```
input ──action──▶ Msg ──update──▶ AppState + Effects
                                      │
              Msg ◀──run_effect── worker thread (ports)
```

- The desktop turns an action into a `Msg`. `update` changes `AppState` and returns the `Effect`s it needs. It does no IO.
- `run_effect` performs one effect against the ports and returns the `Msg` with its result. Ports are synchronous and blocking, so effects run off the UI thread. Nothing else calls a port.
- The desktop projects `AppState` into one coherent `app.model` record through pure functions in `app::view`, one per region. It republishes only the sections whose inputs changed and compares shared values by identity, never deeply on the UI thread. Diff rows are served on demand by index, not published as a list.

## Patterns

**Every reply carries its request.** A read starts with a request id (or a ticket for a panel session) and its reply is accepted only if that id is still current. A newer request, a navigation, a project switch or a manual reload supersedes what is in flight. A late reply never changes what the reader sees.

**Keep the last good state.** A failed or transient read keeps the last accepted value on screen and sets a short Spanish notice. Nothing panics and nothing is left `Loading`. Only a missing file defaults silently; an unreadable one blocks writes to what it holds (a review, the repository's guide rules) so nothing overwrites it.

**Optimistic writes, joined on exit.** The UI shows a change before its save returns. Saves run on one worker; project switches, Home reloads and closing the window wait for pending writes. A write that still fails refuses the first close with a notice.

**Unknown is not failure.** Sending to a thread has three outcomes: delivered, certainly not delivered, and unknown (a timeout or an unreadable reply after dispatch may still have reached the thread). Only a confirmed delivery clears feedback.

**Stable identity, captured early.** Anything that outlives a refresh is keyed by something a refresh cannot reuse: the checkout path, not the workspace name; the file path and line range captured when composing, not a row index; full commit ids, not short ones. Core revalidates the identity before applying a result.

**The accepted diff is the surface.** Once a diff is accepted, everything derives from it: header totals, navigation, the palette, context, seen fingerprints, comment targets and the guide's staleness. When either endpoint changes, positional state that cannot be reused is invalidated and comments whose anchors no longer match show as outdated, never lost.

**The reading position is a decision.** After rows change, core chooses the row to keep in view and whether to keep its pixel inset; the host publishes it and the view applies it before the frame paints. A refresh maps the position by file path and offset within the file.

**Settings filter projections, not data.** Hiding generated files, lockfiles or unchanged workspaces changes what the tree, the lists and navigation show. It never changes the diff, its identity, drafts or seen flags. Simplified tests are a projection too: draft anchors and comment targets are checked against the accepted diff and its verified context, never against the outline rows. The whole-file text an outline needs is read apart from the reader's own context expansion, a few files at a time, only once the checkout is confirmed, and parsed off the UI thread.

**Lists take their final shape.** A list shows a row only once nothing still due can remove it, so no row appears and then leaves. Under `hide_empty`, a workspace whose stats are not known yet stays out until its first read answers. Core remembers the stats of each completed read by project root, workspace, checkout path and head (`AppState::known_stats`), so a reload or a project switch shows a known-empty workspace as empty at once rather than for the length of a read; a moved head or a failed read gets no fallback. A workspace no read will decide (a failed read, a live recovery entry) stays visible. An empty list is final only once every listing and first read behind it has answered (Home's `settled`), and an item moves at most once: a project with nothing to list goes after the others once its listing is known (`SidebarProject.inert`).

**Derive from the real parent.** Stack connectors, sidebar trees and level order come from each item's actual parent, never from its indent or position.

**Bounded caches.** Ready workspaces are cached by project root, workspace and checkout path under one budget for every project (entries and parsed bytes). A project switch keeps the other projects' entries, so going back restores a task and its view at once; the arriving project keeps only the entries its listing still shows at the same head. Unvisited entries go first and the current visit, the task a switch is about to open, active work and unsent drafts are protected. Background reads never count as visits.

## Freshness

The desktop runs one background pass at a time, pausing between passes in proportion to how long the last one took (4 s up to 30 s). A watch of the open workspace ([ADR 0010](adr/0010-watch-the-open-workspace.md)) ends that pause when a file outside `.jj` and `.git` changes. A pass refreshes the open view against the working copy, rotates through one other workspace for stats, and reconciles the workspace listing. A fixed pair of commits stays fixed. A diff that did not change publishes nothing, and passive replacement waits while a comment is being written.

## Projects

Reviu opens with every configured project. One is live, with full state; the others are overviews with their workspaces and stats ([ADR 0008](adr/0008-one-live-project-the-rest-as-overviews.md)). Opening a workspace of another project switches the live one in place. Known projects come from the config file.

A switch never waits for what is already known. The clicked task's read starts alongside the new project's listing instead of after it. A task already in the cache opens in the click, on the overview's listing and graph; nothing reads its checkout until the real listing confirms the same root, because the overview's path may now hold another repository. That listing then revalidates it as a poll would, so a moved head or a missing workspace replaces or closes it, and another root or a failed listing fails the switch. A stacked workspace still waits for its fresh parent, because its comparison depends on it.

## Version control

- **Selection.** The nearest enclosing repository marker decides the adapter (`.jj` wins a tie with `.git`). Reviu never switches adapters on a failed command.
- **Read-only.** jj is loaded in process ([ADR 0011](adr/0011-read-jj-in-process.md)). A refresh snapshots the working copy the way `jj` would; every other read leaves it. Git reads never touch the index, refs or worktree.
- **Renames.** Both adapters detect renames on a best-effort basis, so a moved file usually shows as one renamed file, not a deletion and an addition, and an unchanged move has no hunks. jj skips detection when either endpoint is conflicted (its Git backend reads only the first side of a conflict), and never pairs symlinks or empty files.
- **The task.** The diff runs from the fork point of the workspace with trunk to its working copy: what a pull request would show, including uncommitted edits. An explicit comparison replaces both endpoints for the open view.
- **Git snapshots.** A dirty worktree is not a commit. Its review key combines HEAD and a fingerprint of the patch, and is never shown as a commit id.

## State on disk

Reviu writes nothing inside the reviewed repositories. Reviews, guides, thread handoffs and settings live in the app's data directory (`~/Library/Application Support/reviu` on macOS), keyed by a sanitized name plus a hash of the repository root and of the original workspace name, so a rename keeps its review and a reused name at another path does not inherit a handoff. Settings are read before the views mount, so the first frame already has the saved theme and filters.

Preferences (theme, diff, visibility, guide) live in `~/.reviu/config.toml`, the hand-edited file that also lists projects; custom themes, their assignments and window state stay in `settings.json` ([ADR 0012](adr/0012-preferences-in-config-toml.md)). Every writer of the config file validates every key Reviu knows under one lock before it writes, and an invalid file is never rewritten.

## Guide

An agent writes the guide on request through `reviu guide …`, which validates every code reference against a fresh diff before saving ([ADR 0003](adr/0003-guide-is-json-written-on-demand.md)). The format and its rules are in [GUIDE-MODEL.md](GUIDE-MODEL.md). Reading a stop never marks files seen or the task reviewed. A guide is stale when either endpoint of its range differs from the accepted diff. While a guide is awaited, the desktop polls every four seconds: it asks `t3 thread show --messages 0` first and skips the message read when that thread is idle and its `updated_at` has not changed.

## One instance

The first launch holds a lock and serves a socket in the data directory; later launches, including `reviu <path>` from a terminal, forward their request and exit ([ADR 0009](adr/0009-one-instance-behind-a-socket.md)).

## zgx

zgx is pinned to the revision cloned in `.refs/zgx`, so the reference source and the dependency are the same code. Never guess its API: copy the closest pattern from `.refs/zgx` or Zeron and say which file it came from.
