# Reviu

[![CI](https://github.com/mikededo/reviu/actions/workflows/ci.yml/badge.svg)](https://github.com/mikededo/reviu/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/mikededo/reviu)](https://github.com/mikededo/reviu/releases/latest)

A macOS app to review what a coding agent changed in a jj workspace or a Git worktree, before or without a pull request.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="apps/docs/public/screenshots/changes-dark.webp">
  <img src="apps/docs/public/screenshots/changes-light.webp" alt="Reviu showing a diff with a comment saved under a changed line">
</picture>

Reviu reads the repository on your disk. You open the workspace the agent worked in, read the diff, comment on the lines that need it and send everything back in one message. There is nothing to push first.

**[Documentation](https://mikededo.github.io/reviu/docs/)** · [Install](https://mikededo.github.io/reviu/docs/install/) · [How it works](https://mikededo.github.io/reviu/docs/internals/architecture/) · [Decisions](https://mikededo.github.io/reviu/docs/decisions/)

## What you can do

- **See every workspace in one place**, across projects, with what changed and whether you reviewed it.
- **Read the diff** unified or split, expand its context, and mark files as seen. A file the agent changes again comes back on its own.
- **Compare what you need**: the whole task, one level of a stack, or only what is new since your last review.
- **Comment on lines** and send the feedback to a [T3 Code](https://t3.codes) thread, or copy it as text for any other agent.
- **Ask for a guide** when a change is hard to follow. The agent that wrote it explains it one idea at a time.

<table>
  <tr>
    <th>Guide</th>
    <th>Comments</th>
  </tr>
  <tr>
    <td>
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="apps/docs/public/screenshots/guide-dark.webp">
        <img src="apps/docs/public/screenshots/guide-light.webp" alt="A guide stop with a diagram of a calculation before and after the change">
      </picture>
    </td>
    <td>
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="apps/docs/public/screenshots/comments-dark.webp">
        <img src="apps/docs/public/screenshots/comments-light.webp" alt="The comments panel, ready to send">
      </picture>
    </td>
  </tr>
</table>

Reviu never edits, stages or moves your commits. Its interface is in Spanish only for now.

## Install

Download the app for Apple silicon from the [latest release](https://github.com/mikededo/reviu/releases/latest) and move it to `/Applications`. It is not notarized by Apple, so clear the quarantine mark once:

```sh
xattr -dr com.apple.quarantine /Applications/Reviu.app
```

Or build it, which also installs the `reviu` command and keeps itself up to date from `main`:

```sh
git clone https://github.com/mikededo/reviu.git
cd reviu
./scripts/install-app.sh
```

Then run `reviu` in a repository. When an agent finishes a task, it can bring its workspace to the front with `reviu open --workspace <path>`.

## Develop

```sh
cargo run -p reviu-desktop   # live reload for the Luau views
./check.sh                   # format, lints, tests and dependency audit
```

`check.sh` needs `git`, `jj`, [`luau-lsp`](https://github.com/JohnnyMorganz/luau-lsp/releases) and `cargo-audit`, plus the JetBrainsMono Nerd Font. The [contributing page](https://mikededo.github.io/reviu/docs/contributing/) covers the rest, including releases. [Status](docs/STATUS.md) lists known limits and what nobody has checked by hand yet.

## Licence

[MIT](LICENSE).
