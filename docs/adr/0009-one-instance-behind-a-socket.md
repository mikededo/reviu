# One Reviu per user, reached through a local socket

Reviu already switches projects in the same window so that two writers never share a review or the settings. Two processes would break that rule, and an agent that finishes a task needs a way to show its workspace without starting a second window. So the first Reviu takes an advisory lock, `instance.lock`, in the data directory and listens on `instance.sock` next to it, or on a socket in `$TMPDIR` named after the data directory when that path is too long for a Unix socket. Later launches forward requests to the running window rather than opening another.

An open behaves like the reader choosing that project with `⌘O` and then the workspace: it waits for pending review writes, and is refused while feedback could not be saved. It never discards a draft. The new project becomes live and the previous one becomes an overview ([ADR 0008](0008-one-live-project-the-rest-as-overviews.md)).

## Considered options

- **A `reviu://` URL scheme.** macOS delivers the URL to the running app, but only for a packaged `.app` with the scheme registered. Reviu installed as a bare executable when this was decided; it now installs `Reviu.app`, so that obstacle is gone. The other one stands: T3 Code refuses to open custom schemes from a thread and opens only `http(s)` and editor links. A scheme can still be added later on top of the same request.
- **Several windows.** Each would need to coordinate writes to the same review files.
- **A lock without a socket.** It prevents a second window but cannot hand it the request.

## Consequences

- Unix only: the socket is a Unix domain socket.
- Requests with a handoff thread use an extended frame. A window that rejects the unknown frame receives the original request without the thread; old clients still send the original frame.
- **First launch.** Bare `reviu` starts on Home in the current directory's project if there is one, even when launched from a T3 thread.
- **Bare relaunch.** Bare `reviu` brings the window forward on the current directory's project Home, or where it was when the directory is not a repository. Recording a handoff does not open a workspace.
- **Explicit open.** `reviu open [--workspace <path>] [--guide]` starts a detached window if needed, forwards the request and waits for the outcome. It retries the listing once when the checkout is unavailable. It exits 0 on open (printing the workspace) or help, 1 on failure (including cancellation, listing failure or no match after the retry, with the workspaces listed on no match), and 2 on invalid usage.
- **Restart after an update.** The new window is started with an explicit open of the checkout on screen, so the reader returns to that task. From Home, or on a bookmark without a checkout, it opens on Home.
- If the lock cannot be created, the window still starts. If only the socket fails, the window keeps the lock: later launches report the error instead of opening a second window.
