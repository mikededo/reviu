# Local code review

Review changes in a local workspace before or without opening a pull request.

## Language

**Workspace**: A working copy of a repository, such as a jj workspace or a Git worktree. A repository can have several workspaces.
_Avoid_: Worktree as an umbrella term.

**Thread**: A conversation with an agent. A **Workspace** can have no threads, one thread, or several.
_Avoid_: Session, process.

**Comment**: A note the reviewer writes on a file, a line or a range of lines of a **Workspace**'s diff, or on a point of its **Guide**. It stays a local draft until it is sent as part of a **Review**.

**Review**: A group of pending **Comments**, optionally with a summary, sent together to one **Thread**.
_Avoid_: Queue, pull request review.

**Guide**: An optional explanation of a **Workspace**'s change that lets the reviewer understand three things: the subject it deals with (for example, a tax rule), how the code implements it, and how the agent worked. An agent writes it on request. See `GUIDE-MODEL.md`.
_Avoid_: Summary, walkthrough.

**Stop**: One idea of a **Guide**, read as a unit: what changed, what the reviewer needs to know, the code and the agent's decisions. On screen: «parada».
_Avoid_: Step, chapter, layer.

**Anchor**: The place a **Comment** points to: a path and, for lines, a side and a range with the text of its first line. An anchor whose lines no longer match the diff on screen is outdated; the comment is kept.

**Seen**: A file of the diff the reviewer has read. It stops being seen when its diff changes.
_Avoid_: Viewed, checked.

**Reviewed**: A **Workspace** whose head the reviewer has accepted. Newer changes make it pending again.

**Project**: A repository Reviu lists. One is live, fully loaded; the others are overviews with their workspaces and counts.

**Stack**: Workspaces or branches built on one another, as a tree of levels above trunk. A stacked workspace's own changes start at its parent's tip.
