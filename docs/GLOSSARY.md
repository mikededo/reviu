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

**Guide**: An optional explanation of a **Workspace**'s change that lets the reviewer understand three things: the subject it deals with (for example, a tax rule), how the code implements it, and how the agent worked. An agent writes it on request. See `GUIDE-MODEL.md`.
_Avoid_: Summary, walkthrough.

**Stop**: One idea of a **Guide**, read as a unit: what changed, what the reviewer needs to know, the code and the agent's decisions. On screen: «parada».
_Avoid_: Step, chapter, layer.

**Anchor**: A place in the diff that a **Comment** or a **Guide** item points to: a path, a side and a range of lines, with the text of its first line.

**Seen**: A file of the diff the reviewer has read. It stops being seen when its diff changes.
_Avoid_: Viewed, checked.

**Reviewed**: A **Workspace** whose current head the reviewer has accepted.
