# Reviu

Keep reviewed work read-only. Put UI decisions in `reviu-core::app`. Use Spanish UI copy and English for code and docs.

Consult only what the change touches:

- Scope or feature trade-offs: [Product](docs/PRODUCT.md).
- State ownership, effects or persistence: [Architecture](docs/ARCHITECTURE.md).
- Layout, copy or interaction: [Design](docs/DESIGN.md).
- zgx rendering or input bugs: [Known traps](docs/ZGX-PATTERNS.md).
- Why a hard-to-reverse choice was made, before changing it: [ADRs](docs/adr/).
- Known limits and behaviour nobody has checked by hand: [Status](docs/STATUS.md).
- Home's backdrop and what it costs in memory: [Home memory](docs/HOME-MEMORY.md).
- Website for users, in `apps/docs`: update its pages when what they describe changes. It publishes `docs/adr` as is.
- CI and releases: [Contributing](apps/docs/content/docs/contributing.mdx).
- Picking up, moving or filing a ticket: [Tickets](docs/TICKETS.md).

Run `./check.sh` before handing over.
