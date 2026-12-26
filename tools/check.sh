#!/bin/sh
# Type-checks every package of workspace.blood, one after the other, and says which failed.
cd "$(dirname "$0")/.."
bad=
for p in $(sed -n 's/.*members: \[\([^]]*\)\].*/\1/p' workspace.blood | tr -d '",'); do
  echo "== $p"
  ./sandboxed-blood check "$p" || bad="$bad $p"
done
[ -z "$bad" ] || { echo "failed:$bad" >&2; exit 1; }
