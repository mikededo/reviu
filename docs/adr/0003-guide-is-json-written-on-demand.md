# The guide is a JSON file an agent writes on request

A guide written while the agent works captures reasoning better, but it would make every small task pay for a guide nobody reads. The guide is requested from Reviu after the work is done, and the T3 thread that made the change writes it when possible, from the diff and its own conversation. Once it exists, that thread keeps it up to date as it continues. It is JSON, not Markdown: every point needs a stable id (the reviewer's comment attaches to it) and exact anchors into the code, and Reviu must be able to reject a broken guide.

The agent hands a draft to `reviu guide save` instead of writing into Reviu's directory. Only a valid guide ever replaces the previous one, the commit ids and dates come from Reviu, and images are copied so they outlive the thread. `reviu guide brief` gives any agent the instructions, the reviewer's rules and the state of the workspace, so nothing has to be installed in the reviewed repository or in the agent.

A guide explains the change Reviu opens the workspace on: from the trunk, or from the tip of the workspace it is stacked on. A thread that worked on several levels of a stack would otherwise explain the level below again, and the guide would never match the diff next to it.

## Considered Options

- **A decision log the agent keeps while working, required in `AGENTS.md`.** Kept as a light, optional habit: it improves the guide, it is not a condition for one.
- **Markdown with conventions.** Readable without Reviu, but anchors and ids break silently.
- **Reviu runs its own agent.** T3 already knows the workspace and the conversation, and the guide stays traceable as a normal thread.
- **The agent writes the final file itself.** Simpler, but a half-written or invalid file would replace a good guide, and every agent would have to know where and how Reviu stores it.
- **An installed skill as the only instructions.** It goes stale, and cannot hold the rules I keep in Reviu. A skill may exist, but it only points to `reviu guide brief`.
