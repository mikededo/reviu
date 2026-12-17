# 0006. Custom themes store overrides on an included theme

A custom theme names an included theme as its base (Zeron Dark or GitHub Light) and stores only the tokens the reader changed. It lives in `settings.json` with the assignments that use it.

- A correction to an included theme reaches every custom theme that did not touch that token. The cost: a custom theme can shift slightly after an update.
- One file and one atomic write keep a theme and its assignment consistent. The cost: an older Reviu rejects the newer file, reports it and leaves it untouched.
- Token defaults stay in `ui/ds/theme.luau`. Core owns the catalog: which tokens can change, their group, label, type and limits. A test fails when the two disagree.
- Values outside the catalog or its limits are never applied, so a hand-edited file cannot make the window unusable. Colours have no contrast limit; the native menu can return to the included themes.
