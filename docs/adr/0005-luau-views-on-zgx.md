# Draw zgx views in Luau and host them in Rust

Reviu uses zgx's Luau views, as Zeron does, rather than building sticky file headers and animation timing from scratch in Rust. A prototype exposed 20,000 Rust-owned rows to a virtual list, pinned a header, and exercised user actions and background results across the bridge. That proves the bridge works, not that scrolling a real diff meets the frame budget.

## Consequences

The bridge adds a second language and a runtime contract. Rust owns the review state and exposes view models, with diff rows fetched on demand. Luau owns visual interaction state and forwards intent. Test the bridge with `TestApp` and keep review behaviour in `reviu-core` as specified in [ADR 0002](0002-ui-decisions-live-in-core.md).
