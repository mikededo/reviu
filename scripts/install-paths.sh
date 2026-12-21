app_dir=${REVIU_APP_DIR:-/Applications}
bin_dir=${REVIU_BIN_DIR:-$HOME/.cargo/bin}
state="$HOME/.local/state/reviu"

exists() { [ -e "$1" ] || [ -L "$1" ]; }
restore_previous() {
  if ! exists "$1" && exists "$1.previous"; then
    mv "$1.previous" "$1"
  fi
}

recover_install() {
  restore_previous "$app_dir/Reviu.app"
  restore_previous "$bin_dir/reviu"
}
