# Agents answer each comment through their own file

A sent comment already leaves the review file with a stable id when the message is delivered. The agent answers each id through `reviu feedback reply`, and Reviu shows the answer under that comment until the reviewer resolves it. Answers live in `feedback-answers.json` beside `guide-plan.json`, as a map from comment id to `{ body, written_at }`. Only the command line writes it, under a file lock and with an atomic write; the window only reads it. Each write drops answers whose comment has left the review. An unreadable answers file is an error in the command line. In the window it keeps the answers already shown this session and shows none if there were none, without turning the review unreadable or blocking drafts and sending.

An answer never resolves a comment. The reviewer can answer an answered comment with a follow-up draft on the same target, which carries `reply_to` and is sent as one more comment.

## Considered options

- **The command line writes the review file.** The window owns that file and saves whole snapshots; two writers would lose edits or need the window to translate every answer into a review change.
- **Parse answers out of the thread.** Thread text has no stable shape, replies may be edited or split, and reading a thread does not make an answer belong to a comment.
- **Send them over the app's socket.** Answers must work with the window closed, and the socket only reaches a running window; the file stays the single source both sides can read.
