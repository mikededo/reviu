# Read jj in process

Each `jj` process paid its startup before doing the work, and opened the repository from scratch. The reads that follow one another — the diff, the file list, the stack, a file at a commit — share one loaded workspace instead.

## Considered options

- **Keep spawning `jj`.** The behavior is the binary the user has installed. Every read pays the process and reloads the repository.
- **A long-running `jj` daemon.** Nothing in jj speaks that protocol, and a daemon is another process to supervise.
- **`jj-lib` 0.47.1 in process.** The same library as the installed `jj`. The workspace stays open. A later read reloads the view only when the operation changed. A refresh snapshots the working copy the way `jj` would, including the colocated Git export. Divergent operation heads are not merged.

## Consequences

`reviu-jj` depends on `jj-lib` and `jj-cli` at 0.47.1, the version of the `jj` used when this was written. A newer jj on disk can read a repository this library cannot, until the dependency moves with it. The Git adapter is unchanged.

Another jj writer can publish between Reviu's last operation-head check and the publication of its snapshot, as with two concurrent `jj` commands. That leaves two operation heads: Reviu reports them without merging them, and the next `jj` command reconciles them.
