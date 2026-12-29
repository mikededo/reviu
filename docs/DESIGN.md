# Design System: Reviu

## Overview

**La mesa de revisión.** Code and the guide are the paper. Everything around them should help the reader keep their place. Aim for Linear’s density and precision without competing with the text.

## Colors

Reserve amber for the guide and blue for the reviewer’s own notes. Keep additions and deletions distinct from both. Use the same meanings in light and dark themes. Choose roles from [the theme](../apps/desktop/ui/ds/theme.luau), not literal colours. Green marks additions and completed states, red marks deletions and errors, the accent marks controls, selection and find matches (the current one stronger), and warnings are neutral. Find marks keep syntax legible and add an accent underline; the current match uses solid accent with full-strength accent ink, even on faded lines.
Changed words sit on a stronger add or delete wash; lines whose only change is spaces fade their code while the gutter, selection and labels stay full, and moved lines keep a quieter red or green with a quiet margin note at the row’s end: an arrow icon and the short file and line, with contrast of at least 4.5:1. Code wraps before the note; with wrap off the note uses at most 40% of the code cell and fades into the row’s colour at its left edge. Drop the name before the number when space runs out; the full words and path live in its tooltip and accessible label.

An included theme maps its own palette onto these roles: its amber for the guide, its blue for notes, and a third hue for the accent. Show a theme with its own colours wherever it is offered, never with the applied ones. Lead the themes of an appearance with its default theme, Reviu Dark or Reviu Light, then list the others by name, the base theme and the custom ones among the included.

## Typography

Use monospace for code and identifiers. Let names lead; truncate them before displacing actions. Prefer a short Spanish label or a count over a sentence explaining the interface.

## Vocabulary

A *workspace* is the checkout on disk and its sidebar row. A *tarea* is the work being reviewed: the guide, the full comparison and the mark *Revisada* refer to the task. Mark a guide stop *leída*, a file *visto* and a task *revisada*.

Use *ocultar* to leave files or workspaces out of view, *filtrar* to narrow a visible tree, and *buscar* to jump to a result, as in ⌘K and ⌘P. Use *Abrir hilo*, *Test* for one and *Tests* for the kind or section. Keep the developer terms *workspace*, *diff*, *stack*, *commit*, *test*, *lockfile*, *token* and *feedback*.

## Layout

Align controls on a shared baseline. Reserve space for late data and hover actions so a target never moves under the pointer. Resize the sidebar, trees and comments panel by one shared edge with a pointer, the arrow keys and a double-click reset; the diff keeps a usable width. Keep rows out of a list until they can appear in their final position. Label only the secondary group, and only when it has rows.

The diff reserves a narrow lane flush with its right edge for the map: solid green and red for changes, a separate blue column for comments, a dim band for seen files, and a translucent thumb for the visible rows. The lane stays empty when the diff fits and is not reserved below 320 pt. Assistive technology skips it.

When large files are still loading, keep the reader on the same line and show the loading status in place of review progress. Keep review actions disabled until the full patch arrives.

Hold guide prose and Markdown documents to a reading measure however wide the window is. Code, figures and tables take the width they need, and tables in the pull request’s description fill its column. Put old and new side by side only when a line fits in each half. A wrapped line continues at its own indentation, capped so code keeps half the width. Fold rows are thin, neutral bands; adjacent folds share one row with a quiet control for each stretch, and the accent stays on their controls’ hover and focus.

## Elevation & Depth

Separate adjacent surfaces by tone or a single hairline. Avoid nested borders. Reserve shadows for menus and dialogs.

## Components

Start with the [shared controls](../apps/desktop/ui/ds/). Give keyboard users access to every action. A row should respond on the pointer’s first frame without changing its hit area.

In the pull request’s description, a reference to Linear or GitHub reads as part of the sentence: the site’s mark, the text’s own colour, medium weight, and an underline on hover. Other links keep the accent and their underline.

What a reader asks about a line opens under that line, as a comment does. Leaving the diff for it is a second, explicit action.

Show success where the action happened. Keep failures visible and actionable. Move a panel as one surface and reverse motion from its current position. Never animate between tasks at the expense of reading continuity.
