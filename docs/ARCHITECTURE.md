# Architecture

## Keep the review independent of the renderer

A toolkit upgrade should not change which file opens or what a shortcut does. If a decision must survive replacing the window, make it in core. Keep focus, hover and pixel measurements in the view. For scroll restoration, core chooses **what** stays in view; the renderer works out **where** to draw it. See [ADR 0002](adr/0002-ui-decisions-live-in-core.md).

## Prefer continuity without trusting stale data

A cached task can make a switch feel immediate. It cannot prove that the same checkout still occupies a path. Before reading from that path, confirm the repository identity. Before applying a reply, check that it still belongs to the reader’s request. A workspace name or row number alone cannot establish either. See [ADR 0008](adr/0008-one-live-project-the-rest-as-overviews.md).

A partial diff can drive reading and navigation while a large patch loads. Only the complete diff can replace a cached review, supply counts, or anchor feedback. Both reads use the same immutable endpoints. A preview never displaces a complete diff already on screen.

A complete diff may reuse work only when the reused part matches what jj would produce. Rendered file patches are cached on disk by paths and file versions, not by range or workspace, so a section never outlives its content. Each keeps the fingerprint review state compares, computed the same way as the parser's. A render that reads a file over 1 MiB uses a store of its own, so gix's delta cache does not keep the file once the diff is shown. Rename detection may skip comparing two files only when their sizes, or the lines both contain, rule out jj's similarity threshold. gix still decides exact matches and the similarity of the pairs left.

Visibility is a reading preference. Derive filtered views from the accepted diff so changing a filter cannot invalidate a draft or make a file look newly reviewed.

## Keep one writer per review file

The window writes a workspace's review file. The agent has its own file for answers to sent comments, `feedback-answers.json`, beside `guide-plan.json`, keyed by sent comment id. Only `reviu feedback reply` writes it, under a file lock and with an atomic replace, pruning answers whose comment left the review. The window reads it and never writes it, so neither side can overwrite the other's edits. An unreadable answers file keeps the answers already shown this session, if there were any, without turning the review unreadable. See [ADR 0014](adr/0014-agents-answer-through-their-own-file.md).

## Treat uncertainty as a separate outcome

An unreadable review is not an empty review. Saving defaults over it could destroy feedback. A timeout after sending is not a rejection either: retrying could send the same message twice. Keep the draft and let the reader verify delivery.

When an unreadable review can be read again while a save is still pending, what is in memory wins: the file predates that save, so its text is older and may already have been sent, deleted or resolved. A delivery confirmed in the meantime keeps its workspace at the old path until the receipt is saved, even if the checkout moved.

Read-only protects the reader’s files and history. A jj snapshot on refresh is intentional: without it, the review could omit uncommitted edits. See [ADR 0004](adr/0004-snapshot-on-open.md).
