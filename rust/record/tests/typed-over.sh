#!/bin/bash
# typed-over.sh BIN [MODE...]: somebody else changes the page being typed in (BIN: record-gpui built with snapshot),
# each case in a sandbox of its own, side by side. OUT=DIR keeps the pictures.
set -u
bin=$1; shift
[ $# -gt 0 ] || set -- lines at-once here composing same-accept same-reject
case_of() {
  local sandbox; sandbox=$(mktemp -d "${TMPDIR:-/tmp}/typedover.XXXXXX")
  for k in HOME XDG_DATA_HOME XDG_CONFIG_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR BAUDE_RUNTIME_DIR RECORD_DATA CLAUDE_CONFIG_DIR; do
    mkdir "$sandbox/$k"; export "$k=$sandbox/$k"
  done
  export BAUDE_SNAPSHOT_RENDER=1 BAUDE_UPDATE=0 BAUDE_SSH=false BAUDE_MENU_BAR=0
  unset WAYLAND_DISPLAY
  touch "$RECORD_DATA/.typed-over-fixture"
  RECORD_ACT=typed-over:$1 "$bin" --snapshot "${OUT:-$sandbox}/$1.png" --scene "${SCENE:-light}" --size 1100x720 >"$sandbox/log" 2>&1
  local ended=$? said="Typed over check passed"
  [ "$1" = same ] && said="Typed over: shown"
  if [ $ended = 0 ] && grep -q "$said" "$sandbox/log"; then echo "$1: passed"; else
    echo "$1: FAILED (exit $ended)"; grep -A1 "Typed over\|panicked" "$sandbox/log" | cut -c1-300; ended=1
  fi
  rm -r "$sandbox"
  return $ended
}
running=()
for mode in "$@"; do case_of "$mode" & running+=($!); done
failed=0
for one in "${running[@]}"; do wait "$one" || failed=1; done
exit $failed
