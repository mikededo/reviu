# UI decisions live in `reviu-core`, views only draw

zgx is young (0.x) and its API changes, so everything the UI decides (which rows a diff has, which file is current, what a command does, what status a workspace shows) lives in `reviu-core::app`, behind ports, with tests that need no window. The zgx views in `apps/desktop` map that state to elements and forward events. Swapping or upgrading the toolkit then touches one crate, and behaviour stays testable by cheap agents without a GPU.

## Consequences

Core does no I/O. Adapters supply external state through ports so the same inputs produce the same decisions. Clippy catches common calls, not every way to reach the system.

A view that computes something from domain data is a defect, even when it is shorter that way. A key press is input like a click: the view maps the key to an action and core decides what the action does.
