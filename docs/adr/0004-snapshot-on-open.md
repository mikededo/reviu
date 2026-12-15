# Opening a workspace takes a jj snapshot

Reviu is read-only towards the reviewed repo, with one exception: opening or reloading a workspace lets jj snapshot that workspace's working copy. Without it the diff misses whatever the agent edited after its last jj command, and a review of a stale diff is worse than no review. A snapshot records an operation in jj's log and changes no file. Listing workspaces never snapshots, so the sidebar costs nothing and touches nothing.

## Considered Options

- **Always `--ignore-working-copy`.** Truly read-only, but silently stale.
