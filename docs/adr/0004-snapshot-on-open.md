# Opening a workspace takes a jj snapshot

Reviu is read-only towards the reviewed repo, with one exception: opening or reloading a workspace lets jj snapshot that workspace's working copy. Without it the diff misses whatever the agent edited after its last jj command, and a review of a stale diff is worse than no review. A snapshot records working-tree edits in jj's operation log without rewriting working files. It rebases descendants of the working-copy commit and, in a colocated repository, updates Git's `HEAD` and index and exports refs. Listing workspaces never snapshots, so the sidebar costs nothing and touches nothing.

## Considered Options

- **Always `--ignore-working-copy`.** Truly read-only, but silently stale.
