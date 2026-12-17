# Design

How Reviu looks and behaves. The mockup (`mockups/reviu-mockup.html`) is the visual baseline. The corrections below take precedence. **Update this page on every design correction**, in the same change that applies it.

The bar: visually exact against the mockup, and small interactions at the level of Linear. A screen that works but is a few pixels off, flickers, or answers a click late is not done.

## Spacing

Start with zero spacing where surfaces meet. Keep separators, list edges and row fills flush. Apply spacing inside controls and between distinct groups. Use the same geometry in both appearances. Prefer the standard theme aliases in styles and the numeric measures in `ui/ds/metrics.luau` for arithmetic and extended tokens.

| Space (pt) | Token | Use |
| --- | --- | --- |
| 2, 4 | `$space.1`, `$space.2` | Small marks, inset controls, a label and its value |
| 6 | `$space.3` | Icon and label, adjacent actions, tightly related lines |
| 8 | `$space.4` | Distinct metadata within one group |
| 10 | `Metrics.compact` | Compact button padding and vertical workspace padding |
| 12 | `$space.5` | Group boundaries and the card grid |
| 14 | `$reviu.size.contentInset` | Common leading edge within each pane |
| 16, 20, 24 | `$space.6` through `$space.8` | Card interiors, panels and empty states |
| 32, 48 | `Metrics.section`, `Metrics.page` | Sections and page margins |

Use a 14 pt icon slot followed by 6 pt in file headers and context actions. Keep the path, status and counts 8 pt apart. Balance the context divider with 12 pt on each side. Below 340 pt of strip width, keep the expand action and line count, omit the adjacent range and shorten the count label. Keep the action inside its strip. Leave 6 pt of breathing room after a unified sign and 10 pt after a split line number. Align notes and inline cards to those code origins. In each 19 pt line box, shift JetBrains Mono code and line numbers down 1 pt to center the visible ink. Keep gutter targets, cell backgrounds and selection overlays at the original row edges. Preserve the 36 pt file bars and 28 pt context strips.

## Look

- **Shell.** The sidebar sits on the window background. The content is one rounded panel with a margin around it, as in Linear.
- **Title bar.** On macOS the window uses the native inset title bar: the system traffic lights sit over the sidebar's single top row, which reserves their width before the theme button. When collapsed, keep a drag area and reopen button clear of the controls. Never draw fake window controls. The whole row drags the window while its buttons keep their clicks. In full screen, when the native controls hide, the row closes up flush.
- **Themes.** Zeron Dark and GitHub Light, with Zeron's exact values. The app follows the system appearance and can be switched.
- **Type.** Inter Variable for the interface, with its default letterforms (no `cv11`, no `ss03`). Use JetBrainsMono Nerd Font Mono at weight 300 for code, project names, revision ids and signed change counts, including individual spans within an Inter sentence. Regular reads heavy at these sizes.
- **Icons.** Phosphor, as SVG files drawn with the current text colour. Files carry a language icon tinted from the theme.
- **Tokens.** Every colour, size, radius, space and duration comes from a named token. The token set is the mockup's `:root` block, whose colours map to Zeron's theme tokens. No literal value in a screen.
- **Colour meaning.** Amber is what comes from the guide. Blue is the reviewer's own comments.
- **Scrolling.** Keep mouse, trackpad and keyboard scrolling. Follow the native gesture and its momentum. As highlighting finishes, keep resolved lines mounted so scrolling and selection stay continuous. Never draw scrollbar tracks or thumbs. A panel divider has no shadow.
- **One border per surface.** A bordered element never sits directly inside another bordered element. No double lines between a header and its content.
- **Alignment.** Controls in a row share one height and one baseline. An icon sits to the left of its label. A highlighted row never touches or crosses the panel's rounded corner.
- **Search hover.** Hover and pressed change the search row's border, background and icon, while *Buscar…* stays `$text.tertiary`. Recolouring that label desyncs zgx's incremental accessibility tree and panics on scroll; remove the fixed colour once pinned zgx updates label colour there.

## Lean

- No visible shortcut hints, except `⌘K`.
- No explanatory paragraphs, no tutorials, no filler sentences. A label or a number, not a sentence about it.
- Lean does not mean empty: removing copy never removes content or function.
- Use a small, quiet icon beside three faint diff lines above an empty state. Keep the title, relevant counts and any action left-aligned. Center empty results in the command palette. Home keeps its diff backdrop.
- Long names stay left-aligned and truncate; they never centre or wrap a row.

## Screens

- **Sidebar.** A collapsible sidebar. No brand label: the theme button sits beside the native controls and the collapse button at the other end. Keep a way to reopen it. Search spans the available width. A flat list of workspaces: a branch icon coloured by status, and the name. Nothing else. *Inicio* is a row like the others, same radius.
  - Unreviewed: blue. New changes: amber. Feedback sent: the text's blue. Reviewed: green. Agent working: grey, and the row is dimmed. The footer gear uses the same 30 pt height as those rows.
  - Right click: mark reviewed, unmark, hide.
- **Home.** The session header with its actions, then every workspace as a card, two columns. Behind the content, keep the glow and a faint diff at all window sizes, including maximized Retina windows. Match the mockup’s elliptical fade toward the edges. Decoration never competes with text. Size the backdrop to the visible panel. Keep it fixed while the cards scroll. Raised buttons must ease between the visible endpoint colors without flashing on entry, exit or reversal. Outside a repository, keep the Home backdrop, headline and project picker. Show the ⌘O hint and omit session counts and workspace search.
- **Code.** A tree of the changed files only, as on GitHub, with a filter on top. The diff lists those files in the same order as the tree, not the patch order. All files in one scroll; the header of the file being read stays pinned and is replaced by the next one as it arrives. The diff surface keeps keyboard focus and does not draw an outline. Each line number takes 36 pt. The unified view adds a 16 pt sign column. Align notes and inline comments with the code. Use the same 14 pt seen checkbox in tree rows and both header layouts. Keep its label accessible and its footprint fixed. Below 380 pt of file header width, omit the status label and let long paths and counts truncate before clipping the actions. Show a focus ring, toggle once on click or Space and disable the checkbox for unreadable reviews. Shift-click selects a range of visible files in tree order.
- **Tree.** The file filter fills the entire 36 pt row, flush with the file header. Keep the text inset inside the input. The list runs directly from the filter divider to the footer, including during loading. Use a single 1 pt bottom divider aligned with the file header divider, including during loading. Focus shows the caret without a background change or outline. Keep the divider below the tabs. Align folder icons and checkboxes to a consistent depth grid. Each deeper chevron starts on the parent folder icon: the step is the chevron plus the 6 pt gap, not 12 pt. Use square-cornered backgrounds for hover and the current file only. The current file follows the pinned diff header. Use the accent text color for batch-selected filenames, not a second current-row background. Do not add a selection stripe or a tooltip that repeats the label. Scroll only far enough to reveal its row, preserving keyboard focus and the explicit file selection. Defer the reveal while a tree row or its checkbox has keyboard focus so that scrolling cannot unmount the focused control. Respect filters and folded folders. Reveal the current row when it becomes available again. Keep the keyboard focus outline. Show file addition and deletion counts. When the seen ratio changes, ease the progress fill from its displayed width over 120 ms in either direction. Update the count immediately. Set the width immediately on workspace switches and with reduced motion.
- **Widths.** At window widths up to 1260 pt, use the mockup’s compact sidebar and file tree (232 and 264 pt, without file status letters). Above that, use 288 and 320 pt. Loading and loaded views reserve the same widths.
- **Workspace header.** Two rows. The first is the workspace name, status, revision, layout switch and review actions. The second is Código and Guía, only as wide as the file tree and aligned with it. The diff starts on that second row, beside the tabs, so the code is not pushed down by them. Do not add a row for the repo folder, file totals or the ratio. A collapsible header can wait. The review and comments actions sit 2 pt apart. Put the global icon-only layout switch on the first row, never in every file. Sticky file headers push one another out of view. Compact controls reveal on hover and keyboard focus.
- **Local stack.** Next to the workspace title, show a branch icon and the checkout position, for example “2 de 3”. Anchor a compact popover below the control. Connect numbered levels with a continuous vertical line, newest first. Show one literal line per level with the local name and commit subject, truncating with a tooltip. Emphasize the current level. End with a hollow marker and the trunk name. Use the shared button hover, pressed and focus treatments and native popover dismissal. Escape or cancellation preserves the current diff. Choosing a level opens the comparison dialog with both endpoints filled in. Apply only on “Comparar”.
- **Comparison.** The 22 pt revision control opens a shared dialog. Show full task and last review shortcuts above two scrollable columns for the starting and ending revisions. Allow the working copy as the end. Use literal commit subjects and compact IDs.
- **Tabs and Guide.** Match the mockup: put Código and Guía in a separate 36 pt row below the metadata, with an active underline, draft count at right and a single border above the content. Use the full-width empty guide layout, actual change counts and section list. Generation is visibly unavailable, never a fake action.
- **Dialogs.** Match the reference app's `packages/ui/src/components/dialog.tsx` for settings and the command palette. Use 100 ms and CSS ease in both directions. Fade the backdrop and the entire panel together, scaling the panel around its center from 95% to 100% on entry and back to 95% on exit. Keep the closing contents and focus scope until the last frame. Reverse from the current frame on reopen. Reduced motion skips both transitions.
- **Settings.** `⌘,` opens a modal for theme, diff layout, compact controls and visibility. Hiding generated files, lockfiles or unchanged workspaces is opt-in. Center switch knobs vertically with the same 2 px inset at either end, including the track border.
- **Performance bar.** Keep a compact, single line at the bottom of Home and the workspace. Use secondary labels, monospaced values with units and an em dash for missing readings. Keep 8 pt between pairs and reserve space for changing values. Tooltips explain the measurement. Sampling must not move the review or its controls.
- **Command palette.** `⌘K` from anywhere: workspaces, files, guide, actions.

## Interaction

- **Shared controls.** Use `ds/action` for standard text actions and `ds/icon_action` for standalone icon actions. Screens supply the content and command. Keep radius, focus, hover, pressed and disabled styles in the component. Use `ds/button` directly for composed surfaces such as cards and tabs. Use `ds/dialog` for modal surfaces and `ds/empty` for empty-state decoration.

- **Navigation.** Workspace changes stay immediate without page transitions. End the initial palette viewport at a complete result row. Give the command palette a brief entrance and clear pointer hover, distinct from keyboard selection. Respect reduced motion.
- **Buttons.** All design-system action buttons use the full radius, including icon buttons. Use the full radius for the track and every individual option of the layout and theme selectors, including hover, press and selection. List rows, cards, text fields, tabs and checkboxes keep their own shapes.
- **Tooltips.** Use a near-black background with centered off-white text in both themes. Allow 6 pt on each side and 4 pt above and below. Wait 600 ms on first hover. Keep the native timing when moving directly between tooltips.
- **File context.** Keep the top visible row and its exact position when expanding context, including partway through a wrapped line. Reveal context below a hunk header or in place of the trailing control. Use the mockup's 28 pt hunk strip with the unfold icon and “Expandir contexto” before the range. Show the unchanged line count when known. Place “Expandir contexto hasta el final” below the last block. Keep the action flush with the strip and animate its hover background. Preserve line numbers and gutter actions on revealed lines.
- **File comments.** Offer *Comentar archivo* in both regular and compact headers, including the pinned copy. Use the same composer with the path only. Show a blue comment icon in the tree for files with drafts and expose the count to assistive technology. Keep the name aligned.
- **Comments.** In unified changes, both number columns and the sign form one click and drag target for the available side. Keep separate side targets on context lines and in split view. Leave code selectable for copying. In split view, a multiline selection within one column copies only that side, preserving partial first and last lines and skipping gaps. Preview a drag continuously. Clear the preview when the pointer leaves a valid range and cancel the drag if the rows change. On release over a valid line, open one borderless composer up to 720 pt wide just below the last selected line. Keep it docked at the bottom if the anchor is out of view or there is not enough room below it. Keep the editor's sunken background when it is focused. Keep an unfinished line comment in Code when visiting Guide. Allow edits to saved drafts from Guide and restore the pending comment on return once editing finishes. Keep Shift-click available. Slide the 448 pt panel over the workspace body, never through the layout. Keep the diff, tree and scroll position fixed. The panel and all its contents move and fade together in 180 ms. Keep the active composer and its text when the user clicks Editar on another draft. After Save or Cancel, preserve the text until the exit animation ends. In the same panel, show each line excerpt, guide responses in amber with *Retirar*, a general note and the grouped preview of the message. *Eliminar* withdraws a draft before sending. Keep the note, anchors and remaining drafts when the reader closes the panel, changes tab or workspace, or a save fails.
- **Interaction review.** Specify hover, press, keyboard focus, opening, closing and reversal before building each control. Check actual start, intermediate and end frames. A panel moves as one surface: width, border, background, child content and adjacent layout share one timeline with no stagger. Check reduced motion and both themes. A static screenshot or lint pass alone cannot verify this.
- **Immediate.** Hover and pressed states show on the same frame as the pointer. Nothing waits for IO: a click changes the UI first, and the work follows off the UI thread.
- **Motion is short and has a reason.** 120 ms (`--t-fast`) for state changes, 180 ms (`--t-med`) for panels that slide, 100 ms for dialogs, ease-out. Hover feedback starts immediately, then settles smoothly without shifting the hit area. Nothing bounces.
- **No layout shift.** Content that loads later takes the space it was given. A scrollbar, a badge or a status never moves its neighbours.
- **The keyboard does everything.** Vim-style movement (`j`/`k` rows, `n`/`p` changes), `1`/`2` for tabs, `⌘K`. Shortcuts are off while a text field has focus. Focus is always visible and never lost after an action.
- **Position is kept.** Reloading, switching tabs or coming back to a workspace restores the scroll position and the selection.
- **Selection reads as one object.** Selecting a range of lines highlights the gutter and the lines together, with no gaps between rows.
- **Feedback is quiet.** Success shows in place (a check, a changed status). Toasts are for what happened elsewhere or failed.

## Open

- The look of a comment in the diff. The mockup's version is not accepted.
