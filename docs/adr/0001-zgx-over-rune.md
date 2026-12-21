# zgx for the UI, not Rune

Rune ships a diff view with annotations and line-range selection, and a spike measured it with real jj diffs (first frame in 118–184 ms for up to 13 757 changed lines). We still build on zgx: the app should look and feel like Zeron, zgx is the toolkit Zeron is built with, and Zeron's source is a working reference for every pattern we need. The cost is that zgx has no diff component, so Reviu builds its own on zgx's virtual list.

## Considered options

- **Rune for everything.** Fastest path to a diff, but not the design system we want.
- **Rune for the Code tab, zgx for the rest.** Two toolkits in one window.

## Consequences

If the zgx diff cannot scroll a 14 000-line diff smoothly, this decision is reopened before more UI is built on it.
