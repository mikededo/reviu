#!/usr/bin/env bash
# The tools the tests call and the default code font they measure, at fixed versions.
set -euo pipefail
jj_version=0.47.1
jj_sha256=d4b657f622ee50929c8916466dfa3d6a6c17a0a32b50e7b2c793707ec9ebcad7
luau_lsp_version=1.70.1
luau_lsp_sha256=1a2ea1ae4f98f8946cefd970a4b54853e11ab4775e6932faa7f60cf920346567
font_version=3.4.0
font_sha256=f01031f40e48dc29e1112e6b0b0450a2c6cd097f3f35cfff05c55cb311f8034c

bin="$HOME/.local/bin"
fonts="$HOME/.local/share/fonts"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$bin" "$fonts"

fetch() {
  curl -fsSL --retry 3 -o "$work/$1" "$2"
  echo "$3  $work/$1" | sha256sum --check --quiet
}

fetch jj.tar.gz "https://github.com/jj-vcs/jj/releases/download/v$jj_version/jj-v$jj_version-x86_64-unknown-linux-musl.tar.gz" "$jj_sha256"
fetch luau-lsp.zip "https://github.com/JohnnyMorganz/luau-lsp/releases/download/$luau_lsp_version/luau-lsp-linux-x86_64.zip" "$luau_lsp_sha256"
fetch font.ttf "https://raw.githubusercontent.com/ryanoasis/nerd-fonts/v$font_version/patched-fonts/JetBrainsMono/Ligatures/Regular/JetBrainsMonoNerdFontMono-Regular.ttf" "$font_sha256"
tar -xzf "$work/jj.tar.gz" -C "$bin" ./jj
unzip -q "$work/luau-lsp.zip" luau-lsp -d "$bin"
mv "$work/font.ttf" "$fonts/JetBrainsMonoNerdFontMono-Regular.ttf"
chmod +x "$bin/jj" "$bin/luau-lsp"
echo "$bin" >> "$GITHUB_PATH"
