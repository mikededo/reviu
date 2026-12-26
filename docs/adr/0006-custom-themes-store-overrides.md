# Custom themes store overrides on a base theme

Each appearance has one base theme, Zeron Dark or GitHub Light. A custom theme names its appearance and stores only the tokens the reader changed on that base. It lives in `settings.json` with the assignments that use it.

- A correction to a base theme reaches every custom theme that did not touch that token. The cost: a custom theme can shift slightly after an update.
- The other included themes, such as Nord or Solarized Light, are overrides of the same kind, kept in core. Duplicating one copies its colours into the custom theme. The cost: a later correction to that included theme does not reach the copy. Assigning one stores its id and adds no field, so a Reviu that already reads custom themes still reads the file and shows the base theme, as it does for any id it cannot resolve. A custom theme whose id is an included theme's, which only a hand-edited file can hold, takes its place.
- One file and one atomic write keep a theme and its assignment consistent. The cost: a Reviu from before custom themes rejects the newer file, reports it and leaves it untouched.
- Token defaults stay in `ui/ds/theme.luau`. Core owns the catalog: which tokens can change, their group, label, type and limits. A test fails when the two disagree.
- Values outside the catalog or its limits are never applied, so a hand-edited file cannot make the window unusable. Colours have no contrast limit; the native menu can return to the base themes.
