# Read pull requests through gh, and only read them

Reviu was for reviewing before or without a pull request, and a link to one was enough. Once a branch has a pull request, its description says what the change is for and its checks say what already fails. Going to the browser for both breaks the reading. So the header shows a button when the branch on screen has a pull request, and it opens a dialog with the description, checks, reviews, issue and target branch.

Reviu shows the pull request and never acts on it. Replying, approving, rerunning a check or editing the text stays on GitHub.

## Considered options

- **Only a link.** Nothing to maintain, and it does not answer the question the reader has while reading the diff.
- **GitHub's API with a token of Reviu's own.** It needs a login flow, a place to store the token and support for each GitHub host.
- **The user's `gh`.** Chosen. It already holds the login and knows the repository's host. It joins `git` and `t3` as a command Reviu runs, and it is optional.

## Consequences

- Without `gh`, without a login or outside GitHub there is no button and no error: that is the normal state of many repositories. If a reading fails once the pull request is known, it stays with **No se pudo actualizar**.
- The pull request is found by the name of the branch the checkout is on: the current branch in Git, the nearest bookmark in jj, and none on the trunk. A repository `gh` cannot recognise from its folder, such as a jj repository without a colocated Git one, shows none. A pull request from a fork shows none either, because `gh` matches a fork's branch by name alone and could show somebody else's.
- Checks go stale. Reviu reads when a workspace opens, when the dialog opens and, for an open or draft pull request, 30 seconds after each reading while the dialog stays open. With the dialog closed nothing polls.
- What is on screen can differ from what is on GitHub. The dialog counts the commits that are not in the pull request, or says that the two do not match when history was rewritten or somebody else pushed.
