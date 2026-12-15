# The guide is a JSON file an agent writes on request

A guide written while the agent works captures reasoning better, but it would make every small task pay for a guide nobody reads. The guide is requested from Reviu after the work is done, and an agent in a T3 thread writes it from the diff and the thread's conversation. It is JSON, not Markdown: every point needs a stable id (the reviewer's response attaches to it) and exact anchors into the diff, and Reviu must be able to reject a broken guide. The agent chooses the sections and their order, so the format can change without changing the model.

## Considered Options

- **A decision log the agent keeps while working, required in `AGENTS.md`.** Kept as a light, optional habit: it improves the guide, it is not a condition for one.
- **Markdown with conventions.** Readable without Reviu, but anchors and ids break silently.
- **Reviu runs its own agent.** T3 already knows the workspace and the conversation, and the guide stays traceable as a normal thread.
