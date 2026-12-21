# Loose bookmarks are workspaces without a checkout

List the heads of local, resolved jj bookmarks outside trunk and all working-copy histories. Model them as workspaces without a checkout so the same task diff, review, drafts and navigation work for a bookmark. Reads use the bookmark's commit, never the default working copy, even though its path opens the same repository.

## Considered options

- **A separate review entity.** Rejected because entries, reviews and open behavior would have to be duplicated or abstracted across both kinds.
- **Require a jj workspace.** Rejected because reviewing a bookmark should not require creating a working copy or changing repository state.

## Consequences

- A loose bookmark cannot stack as a workspace or launch an editor or terminal. A chain of bookmarks is reviewed from its head, with earlier bookmarks available as levels.
- Checkout handoffs do not select a thread for a bookmark. The reviewer can still select a project thread or start a new one.
- Guide authoring stays checkout-only. Supporting bookmark guides later requires an explicit bookmark selector instead of resolving a checkout path.
