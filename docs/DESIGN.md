---
name: Reviu
description: A quiet desk for reading what an agent wrote and answering it.
colors:
  window: "#0e0e10"
  sidebar: "#19191b"
  surface: "#161617"
  raised: "#1c1c1e"
  inset: "#0b0b0c"
  menu: "#1c1c1f"
  line: "#ffffff12"
  line-strong: "#ffffff2e"
  ink: "#ededef"
  ink-secondary: "#ededef99"
  ink-tertiary: "#ededef6b"
  ink-disabled: "#ededef47"
  primary-fill: "#ececee"
  accent: "#9277b0"
  accent-ink: "#c6bbfe"
  added: "#5dc496"
  removed: "#f9837b"
  warning: "#f5c283"
  guide-amber: "#e9a64b"
  mine-blue: "#60a5fa"
typography:
  body:
    fontFamily: "Inter Variable"
    fontSize: "13pt"
    fontWeight: 400
    lineHeight: "18.2pt"
  label:
    fontFamily: "Inter Variable"
    fontSize: "11pt"
    fontWeight: 400
    lineHeight: "15.4pt"
  title:
    fontFamily: "Inter Variable"
    fontSize: "15pt"
    fontWeight: 600
    lineHeight: "21pt"
  doc:
    fontFamily: "Inter Variable"
    fontSize: "15pt"
    fontWeight: 400
    lineHeight: "21.87pt"
  code:
    fontFamily: "JetBrainsMono Nerd Font Mono"
    fontSize: "13pt"
    fontWeight: 300
    lineHeight: "19pt"
rounded:
  sm: "3pt"
  md: "5pt"
  lg: "7pt"
  xl: "10pt"
  full: "999pt"
spacing:
  "1": "2pt"
  "2": "4pt"
  "3": "6pt"
  "4": "8pt"
  compact: "10pt"
  "5": "12pt"
  content-inset: "14pt"
  "6": "16pt"
  "7": "20pt"
  "8": "24pt"
  section: "32pt"
  page: "48pt"
components:
  action:
    backgroundColor: "{colors.raised}"
    textColor: "{colors.ink}"
    rounded: "{rounded.full}"
    padding: "0 10pt"
    height: "28pt"
  action-primary:
    backgroundColor: "{colors.primary-fill}"
    textColor: "{colors.window}"
    rounded: "{rounded.full}"
    padding: "0 16pt"
    height: "32pt"
  icon-action:
    textColor: "{colors.ink-secondary}"
    rounded: "{rounded.full}"
    size: "24pt"
  view-pill:
    textColor: "{colors.ink}"
    rounded: "{rounded.full}"
    padding: "0 10pt"
    height: "26pt"
  sidebar-row:
    textColor: "{colors.ink}"
    rounded: "{rounded.md}"
    height: "30pt"
  list-row:
    textColor: "{colors.ink}"
    height: "26pt"
  tooltip:
    textColor: "{colors.ink}"
    rounded: "{rounded.md}"
    padding: "4pt 6pt"
    typography: "{typography.label}"
  seen-checkbox:
    rounded: "{rounded.sm}"
    size: "14pt"
  status-circle:
    size: "14pt"
---

# Design System: Reviu

The values above are Zeron Dark. The source of truth for every token, in both themes, is `apps/desktop/ui/ds/theme.luau`; layout arithmetic lives in `apps/desktop/ui/ds/metrics.luau`. This page says how to use them. How a particular screen behaves is in its code and its tests: read `apps/desktop/ui/screens/` and the state in `crates/core/src/app` before changing one.

**Update this page in the same change as any design correction that applies beyond one screen.**

## Overview

**Creative North Star: "La mesa de revisión"**

Reviu is a review desk. The reader sits down with what an agent wrote, reads it in order, marks what they have seen and leaves notes in the margin, then hands the notes back. Everything on the desk serves that reading: the code and the guide are the paper, and the app is the furniture around them. The furniture is dark wood: quiet, flat, the same height everywhere, never asking for attention.

The bar is Linear. A screen that works but sits a point off, flickers, or answers a click one frame late is not done. Density is high and calm: small type, tight rows, no decoration that competes with text. Colour is rare and always means something.

We reject dashboards (counts, charts and cards for their own sake), tutorials and explanatory copy, web-page chrome inside a native app (fake window controls, scrollbars, toasts for every success), and visual noise that only proves the UI is alive (spinners on idle windows, bouncing, staggered entrances).

**Key Characteristics:**
- One rounded panel on the window background, with the sidebar beside it, as in Linear.
- Flat surfaces separated by tone and single hairlines, not by shadows.
- Inter for the interface, JetBrains Mono at weight 300 for anything that is code or an identifier.
- Two meaningful colours: amber for the guide, blue for the reviewer's own comments.
- Every action answers on the same frame; nothing waits for IO.
- The keyboard reaches everything.

## Colors

A near-black, near-neutral palette (GitHub Light in the light appearance) where colour carries meaning, never decoration.

### Primary
- **Primary Fill** (#ececee dark, #1f2328 light): the one dark (or light, in dark mode) action of a view: *Leída y siguiente*, *Enviar*, the selected view pill. One per view.
- **Accent** (#9277b0, ink #c6bbfe): focus, selection and the current item. Not for actions.

### Semantic
- **Added** (#5dc496) and **Removed** (#f9837b): diff signs, change counts and their faint row tints. Nowhere else.
- **Guide Amber** (#e9a64b): whatever comes from the guide: its notices, its stops, its marks in the diff.
- **Mine Blue** (#60a5fa): the reviewer's own comments and drafts, and the *feedback sent* status.
- **Warning** (#f5c283): a stale or degraded state that is not the guide.

### Neutral
- **Window** (#0e0e10) under everything; **Sidebar** (#19191b); **Surface** (#161617) for the main panel; **Raised** (#1c1c1e) for raised controls and cards; **Inset** (#0b0b0c) for sunken strips and fields; **Menu** (#1c1c1f).
- **Ink** at four strengths: primary (#ededef), secondary (60%), tertiary (42%), disabled (28%).
- **Line** (#ffffff12) for hairlines, **Line Strong** (#ffffff2e) for controls and connectors.

### Named Rules
**The Meaning Rule.** Amber is the guide; blue is the reviewer. A colour never borrows another one's meaning, and status colours never decorate.

**The Token Rule.** Every colour, size, radius, space and duration in a screen comes from a named token or from `Metrics`. A literal number in a view needs `ui.raw(value, "why")`.

**The Two Themes Rule.** Zeron Dark and GitHub Light, with their exact values, following the system appearance; the reader can switch and can create their own themes. Geometry is identical in both.

## Typography

**Body Font:** Inter Variable, with its default letterforms (no `cv11`, no `ss03`).
**Mono Font:** JetBrainsMono Nerd Font Mono at weight 300 for code, file names, paths, project names, revision ids and signed change counts, including single spans inside an Inter sentence. Regular weight reads heavy at these sizes.

### Hierarchy
- **Title** (600, 15pt, 21pt): the workspace name, dialog and empty-state titles.
- **Doc** (400, 15pt, 21.87pt): guide body text. The guide has its own heading scale above it: 17 pt lead, 20 pt block, 32 pt page.
- **Body** (400, 13pt, 18.2pt): the interface default.
- **Label** (400, 11–12pt): secondary metadata, counts, tooltips.
- **Code** (300, 13pt, 19pt): diff, files and excerpts. Code and line numbers shift down 1 pt inside their 19 pt box so the ink sits centred; targets and fills keep the row edges.

**The Truncate Rule.** Names are left-aligned and truncate at the end. They never wrap a row or centre themselves.

**The Label Rule.** A label or a number, never a sentence about it. No explanatory paragraphs, tutorials or filler. Lean never means empty: removing copy never removes content or function. UI copy is Spanish.

## Layout

The window is the sidebar plus one rounded panel. On macOS the native inset title bar is kept: the traffic lights sit over the sidebar's top row, and over the panel the same 44 pt row is the title bar. Never draw fake window controls.

Widths are fixed steps, not fluid: sidebar 288 pt and file tree 320 pt, or 232 and 264 pt at window widths up to 1260 pt. The folded sidebar is a 46 pt rail. The comments panel is at least 448 pt and at most 40% of the window. Loading and loaded views reserve the same widths.

Rows have three heights: 26 pt lists, 30 pt sidebar rows, 36 pt bars (tabs, file headers, filters). A sidebar workspace or level row's fill is 29 pt, centred in its 30 pt pitch, so a hovered row and the selected one never merge. Controls are 28 pt. A line number takes 36 pt and a unified sign 16 pt.

**The Flush Rule.** Start with zero spacing where surfaces meet: separators, list edges and row fills are flush. Spacing goes inside controls and between distinct groups.

**The Rhythm Rule.** 2–4 pt between a mark and its label or a label and its value, 6 pt between an icon and its label or between adjacent actions, 8 pt between metadata in one group, 12 pt between groups, 14 pt as the common leading edge inside a pane, 16–24 pt inside cards and panels, 32–48 pt for sections and page margins.

**The Baseline Rule.** Controls in a row share one height and one baseline. An icon sits left of its label. Things that line up in one place line up everywhere: tree depths, notes with the code they annotate, the sidebar's icons with its chevrons.

**The No-Shift Rule.** Content that loads later takes the space it was given. A badge, a status or a count never moves its neighbours, and a background refresh never rebuilds a pane or moves the line being read.

**The Final Shape Rule.** A list shows only what will stay. A row that a read still due could remove waits for that read instead of appearing and leaving, with nothing in its place, no skeleton; an empty message shows only once every read behind it has answered; an item moves at most once, when its own content is known. So the sidebar puts a project with nothing to list after the others, and the Home island sits where it would sit centred with all five *Recientes* rows and grows down from there, so rows arriving, or fewer rows, never move the search field.

## Elevation & Depth

Flat with tonal layering. Window, sidebar, surface, raised and inset are steps of the same near-black; a hairline separates what tone alone does not.

### Shadow Vocabulary
- **Dialog** (`0 24 64 0 #00000080` dark, `#00000029` light): dialogs and the Home island.
- **Menu** (`0 42 56 -22 #00000052` dark, `0 36 48 -18 #0000001c` light): menus and popovers. The negative spread, made up by the larger offset, keeps the shadow's reach above a panel to about 20 pt; see the popup-window trap in `docs/ZGX-PATTERNS.md`.

Nothing else casts a shadow, a panel divider included.

**The One Border Rule.** A bordered element never sits directly inside another bordered element. No double line between a header and its content.

**The No Scrollbar Rule.** Never draw scrollbar tracks or thumbs. Scrolling follows the native gesture and its momentum, and a list at its end keeps the trackpad gesture without moving or stretching anything around it.

## Shapes

Small radii for surfaces, full radius for actions.

- **Actions are round.** Every design-system action, icon actions included, uses `rounded.full`, as do the tracks and options of segmented controls. List rows, cards, fields, tabs of open files and checkboxes keep their own small radius.
- **Concentric corners.** A rounded thing inside a rounded thing shares its centre: the outer radius is the inner radius plus the inset plus the border. The main panel's 18.5 pt corner comes from the 26 pt view pill, its 4.5 pt inset and the 1 pt border (`Metrics.panel_radius`).
- **Highlighted rows** never touch or cross the panel's rounded corner.
- **Tree lines** are 1 pt strokes in `reviu.stack.connector`, an opaque colour so crossings stay even. Where a line ends it turns in a 3 pt quarter circle; where it continues the junction is square. The stack popover's tree is the sidebar's upside down (parents below): a branch leaves the spine through the same quarter circle (`ds/elbow`), even where the spine continues past it, which makes a rounded fork rather than a square junction; the popover takes the context menu's panel with denser 24 pt rows, and its rows show no tooltip: it would cover the rows below.
- **Icons** are Phosphor, as SVG drawn in the current text colour; files carry a language icon tinted from the theme.

## Components

### Buttons
Quiet until touched. `ds/action` for text commands (raised, ghost, inline, primary), `ds/icon_action` for icon-only ones, `ds/pill` for the guide's round commands; screens supply content and command, the component owns radius, hover, pressed, focus and disabled. `ds/button` directly only for composed surfaces such as cards and tabs.
- **Hover** shows on the same frame as the pointer without moving the hit area. A list row (sidebar, Home, palette, file trees, stack levels, comparison choices, settings navigation, the guide's rail and files) fills and clears at once, because the pointer crosses rows on its way elsewhere and a fade trails behind it; a standalone button settles smoothly. **Pressed** darkens one step and may scale to 97%. A control that opens a popover or a menu keeps its hover look while it is open. **Focus** is a 2 pt ring in the focus colour, offset 1 pt. **Disabled** dims the label and drops hover.

### View pills
Cambios, Guía and Código: 26 pt pills with a full radius and only their label, regular weight, 10 pt each side. The selected one is filled with the primary colour; no underline.

### Segmented controls
`ds/segmented`, in settings and the header's Vista switch: a 28 pt control like its neighbours, a sunken track with a 1 pt subtle line and a 2 pt inset round 22 pt options. The selected option takes the raised fill; others only brighten their ink on hover. An icon option is square and names itself in its tooltip. A toggle that is no choice between the options (*Ajustar las líneas largas*) may share the track after a hairline, styled as an option.

### Status circle
`ds/status_circle`, 14 pt, fills up as the review advances, after Linear: working (a grey ring open at the top, never animated), no changes (dashed ring), unreviewed (empty ring), new changes (amber, half), feedback sent (blue, three quarters), reviewed (green disc with a check). The sidebar, the header, Home and the palette use the same one.

### Rows and trees
Sidebar rows, file trees and lists: hover and the current item fill the row; a batch selection colours the label with the accent, never a second fill. A row's hierarchy hangs from 1 pt tree lines (see Shapes); depth past one level never adds indentation. A project row carries no review count. A project with nothing to list is inert, in the list and in the folded rail: no chevron (its name keeps its place), no hover and no click, but right click still offers its menu.

A workspace row whose own changes hold two or more levels (commits with a bookmark, or a branch in Git) carries a level toggle beside its stats, in the style of the stack's `+N` button: the `branch` icon and the count of levels. It starts folded and stays as left for the session. Unfolded, one row per level hangs from the workspace row, base first, before any stacked workspace: the `branch` icon in the child column, where a stacked workspace's status circle sits, the bookmark name without its first `owner/` segment in secondary text (several bookmarks on one commit share the row, as in the stack popover), and its own stats. The row of the open comparison takes the current fill instead of its workspace. A workspace with one level has no toggle: that level is the task. Rows in the *Sin cambios* group carry no toggle.

### Diff and code
One number column (two in unified diffs, one for a file that exists on one side only, added or deleted) plus the sign, the same type, line height and wrapping in the diff, the guide and Código. Line numbers are the comment targets. A selected range highlights gutter and lines as one block with no gaps. The side of a comparison without code shows faint diagonal lines (`ds/hatch`), unbroken from row to row.

A simplified test file's sort header is a table header for its rows: its status sign sits over theirs and *Test* over the titles. Its hover fills reach one icon gap past the labels instead of moving them.

### Fields and toggles
Settings use switches by default. Each switch row has a 13 pt label with an optional one-line description below it in tertiary 12 pt; 11 pt reads as a footnote under the label. Reserve segmented controls for a choice between named modes (theme mode, diff view).

Fields are inset with a 1 pt line and keep their text inset. `ds/switch` is a 32×18 track with a 14 pt knob inset 2 pt at either end, border included. `ds/seen` is a 14 pt checkbox that shows or hides its check instantly, without drawing or scaling.

### Menus, tooltips, dialogs
- **Context menus** (`ds/menu`): a 264 pt panel on the overlay surface with a 1 pt line, 5 pt padding and 11 pt corners, concentric with its `rounded.md` rows (5 + 5 + the border). It opens with what it acts on, in tertiary mono 11 pt; rows are 28 pt with 10 pt sides and only their label; separators are a 1 pt line 6 pt in from each side with 5 pt above and below. Rows hover, press and take keyboard focus like ghost buttons (`$hover`, `$pressed`), never with a ring or an accent fill. Menus show no shortcut hints, and offer nothing that changes the repository. The thread picker's rows hover the same way.
- **Tooltips** (`ds/tooltip`): near-black with centred off-white text in both themes, 6×4 pt padding, up to 320 pt wide, after 1 s on first hover and native timing between neighbours. Never repeat the visible label.
- **Dialogs** (`ds/dialog`): settings, the palette and the comparison share one, after the reference app's `dialog.tsx`. Settings' header names only the section, in 14 pt regular: the dialog is already Ajustes, so no breadcrumb repeats it.

### Empty states
`ds/empty`: a small quiet icon beside three faint diff lines, then the title, any counts and the action, left-aligned. The palette's empty results and the empty guide are centred.

### Feedback
Success shows in place: a check, a changed status. A toast is only for what happened elsewhere or failed: bottom right, 12 pt from the panel's edges, at least 356 pt wide, its dismiss X 16 pt after the text on its first line.

## Do's and Don'ts

### Do:
- **Do** answer every click on the same frame: the UI changes first and the work follows off the UI thread.
- **Do** keep motion short and purposeful: 120 ms (`motion.duration.fast`) for state changes, 180 ms (`motion.duration.normal`) for panels that slide, 100 ms with CSS `ease` for dialogs, 240 ms `inOut(2)` for folds that move a viewport of code, `out(3)` otherwise.
- **Do** move a panel as one surface: width, border, background, content and the layout beside it share one timeline, with no stagger.
- **Do** fade in a decoration whose shader compiles on first use, the first time it shows in a run, so its unshaded form never flashes: Home's backdrop holds 120 ms, then fades over 320 ms ease-in-out; later visits, and reduced motion after the same wait, show it in one step.
- **Do** reverse an animation from its current frame when it is interrupted, keep closing content mounted until the last frame, and skip motion entirely with reduced motion.
- **Do** keep the reader's place: reloading, switching tabs or returning to a workspace restores the scroll position and the selection.
- **Do** let the keyboard reach everything: `j`/`k` for rows, `n`/`p` for changes, `1`/`2`/`3` for views, `⌘K` for the palette, `⌘P` for files. Single-key shortcuts are off while a text field has focus; ⌘ and ⌃ shortcuts stay on. Focus is always visible and never lost after an action.
- **Do** specify hover, press, focus, opening, closing and reversal before building a control, and check real start, middle and end frames in both themes. A screenshot or a lint pass alone verifies neither.

### Don't:
- **Don't** show shortcut hints, except `⌘K`, `⌘↵` on *Enviar*, `⌘O` on *Abrir proyecto…* and `⌘P` in Código.
- **Don't** add a page transition between workspaces, a bounce, a spinner on an idle window or a staggered entrance.
- **Don't** nest a bordered element in another bordered element, or add a shadow outside dialogs, menus and the Home island.
- **Don't** use a literal colour, size or duration in a screen.
- **Don't** give a box its own per-corner radii or a rounded box per-side borders: on the pinned zgx it breaks every later SVG (see `docs/ZGX-PATTERNS.md`).
- **Don't** add anything that changes the reviewed repository: no rebase, no leaving a stack, no forgetting a workspace. Reviu reads.
