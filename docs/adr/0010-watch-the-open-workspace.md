# Watch the open workspace

The background pass waits 4–30 seconds, so an agent's edit can sit unseen for that long. Polling faster would snapshot and diff on a fixed clock even when nothing changed. Watching the open workspace wakes the same pass when a file changes, and the pause stays the backstop for events the watch drops.

## Considered options

- **Poll every second.** Simple, and it still snapshots a quiet tree.
- **`jj-lib` in process.** Removes process startup, and it does not notice an edit until something asks.
- **Watch the workspace (`notify`).** One dependency. Events under `.jj` and `.git` are ignored, so a snapshot does not schedule another snapshot. The watch is replaced when the open workspace changes, and a failed watch leaves the pause in place.

## Consequences

Reviu depends on `notify`. The watch does not edit the repository. A burst of events collapses into one pass.
