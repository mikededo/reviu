# Preferences live in config.toml

Reviu kept every setting in `settings.json` in the app's data directory, a file nobody edits by hand. The project list already lived in `~/.reviu/config.toml`. Preferences (theme, diff layout, visibility, simplified tests, guide retention and rules) now live there too, so one hand-editable file holds what the reader chooses.

## Considered options

- **Everything in `settings.json`.** One atomic write, and the reader cannot edit or comment it comfortably.
- **Everything in `config.toml`.** One file, and custom themes are large token maps whose theme and assignment must change together ([ADR 0006](0006-custom-themes-store-overrides.md)).
- **Preferences in TOML, app state in JSON.** Chosen. The `SettingsStore` port is unchanged; the store adapter splits the fields.

## Consequences

- A save writes `config.toml` first, then `settings.json`. The two writes are not atomic together; a failed config write leaves `settings.json` untouched, so a legacy value is never lost.
- Reviu rewrites only its own keys and keeps the reader's comments, order and other keys. Every writer (preferences, `add_project`, `remove_project`, seeding) validates every recognised key under the same lock, and an invalid file blocks all of them until it loads cleanly.
- Unknown keys are ignored, so a newer Reviu can add some. A missing key takes its default.
- The first save after upgrading migrates the old values out of `settings.json`. An older Reviu then reads default preferences.
