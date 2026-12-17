# 0009. One Reviu per user, reached through a local socket

Reviu already switches projects in the same window so that two writers never share a review or the settings. Two processes would break that rule, and an agent that finishes a task needs a way to show its workspace without starting a second window. So the first Reviu takes an advisory lock, `instance.lock`, in the data directory and listens on `instance.sock` next to it, or on a socket in `$TMPDIR` named after the data directory when that path is too long for a Unix socket. A later `reviu` or `reviu open` sends its request there and exits. `reviu open` starts a detached window when none is running, then sends the same request, so both paths behave alike.

An open behaves like the reader choosing that project with `⌘O` and then the workspace: it waits for pending review writes, and is refused while feedback could not be saved. It never discards a draft.

## Considered Options

- **A `reviu://` URL scheme.** macOS delivers the URL to the running app, but only for a packaged `.app` with the scheme registered, and Reviu installs as a bare executable. T3 Code also refuses to open custom schemes from a thread: it opens only `http(s)` and editor links. A scheme can still be added later on top of the same request.
- **Several windows.** Each would need to coordinate writes to the same review files.
- **A lock without a socket.** It prevents a second window but cannot hand it the request.

## Consequences

- Unix only: the socket is a Unix domain socket.
- An agent runs `reviu open --workspace <path> [--guide]` instead of posting a link. The command waits until the workspace opens and exits 1 with the reason when it does not.
- If the lock cannot be created, the window still starts. If only the socket fails, the window keeps the lock: later launches report the error instead of opening a second window.
