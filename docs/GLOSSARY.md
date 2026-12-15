# Local code review

Review changes in a local workspace before or without opening a pull request.

## Language

**Workspace**: A working copy of a repository, such as a jj workspace or a Git worktree. A repository can have several workspaces.
_Avoid_: Worktree as an umbrella term.

**Thread**: A conversation with an agent. A **Workspace** can have no threads, one thread, or several.
_Avoid_: Session, process.

**Comment**: A review note about a file, line, or range of lines in the diff of a **Workspace**. It can be sent on its own or included in a **Review**.

**Review**: A group of pending **Comments**, optionally with a summary, sent together to one **Thread**.
_Avoid_: Queue, pull request review.

**Guide**: An optional explanation of a **Workspace**'s change at a large scale: intent, approach, decisions and where to look first. An agent writes it on request. See `GUIDE-MODEL.md`.
_Avoid_: Summary, walkthrough.

**Anchor**: A place in the diff that a **Comment** or a **Guide** item points to: a path, a side and a range of lines, with the text of its first line.

**Seen**: A file of the diff the reviewer has read. It stops being seen when its diff changes.
_Avoid_: Viewed, checked.

**Reviewed**: A **Workspace** whose current head the reviewer has accepted.
