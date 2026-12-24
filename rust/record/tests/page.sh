# Run from the checkout root with the snapshot-enabled Record executable.
set -eu
sandbox=$(mktemp -d /private/tmp/record-page.XXXXXXXX)
echo "$sandbox"
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1
export RECORD_DATA="$sandbox/records"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/baude" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$CLAUDE_CONFIG_DIR" "$XDG_RUNTIME_DIR" "$BAUDE_RUNTIME_DIR" "$RECORD_DATA"
echo '{"signal_chats":{"sample":[false,false]}}' > "$XDG_CONFIG_HOME/baude/settings.json"
test "$HOME" = "$sandbox/home" && test "$BAUDE_SNAPSHOT_RENDER" = 1 || exit 1

python3 - <<'PY'
import os,json,pathlib
page="""# Field observations
We checked the north trail after the storm.

> The upper path is clear.
> Take the bridge on the way back.

## Counts by station
| Station | Rain (mm) |
| --- | ---: |
| North | 12 |
| Valley | 8 |

Visit the two stations again on Friday."""
p=pathlib.Path(os.environ['RECORD_DATA'])/'records.json'
p.write_text(json.dumps(dict(records=[dict(id="log",name="Field notes",pages={"Home":page},page="Home",open=["Home"])],notes="markdown",open="log",zoom=1.3)))
PY

cp "$RECORD_DATA/records.json" "$sandbox/baseline.json"
for mode in view selection drag edit zoom change anchor proposal; do
    cp "$sandbox/baseline.json" "$RECORD_DATA/records.json"
    if test "$mode" = anchor; then
        python3 - <<'LONG'
import os,json,pathlib
p=pathlib.Path(os.environ["RECORD_DATA"])/'records.json'
data=json.loads(p.read_text())
data['records'][0]['pages']['Home'] += ''.join(f'\nStation {i} — Water levels are stable.' for i in range(100))
p.write_text(json.dumps(data))
LONG
    fi
    if test "$mode" = view; then
        "$1" --snapshot "$sandbox/view.png" --size 1100x720 --scene light --scene right-shut
        continue
    fi
    log="$sandbox/$mode.log"
    RECORD_ACT="page-check-$mode" "$1" --snapshot "$sandbox/$mode.png" --size 1100x720 --scene light --scene right-shut >"$log" 2>&1 || { tail "$log";exit 1; }
    grep "Page check passed $mode" "$log" || { tail "$log"; exit 1; }
done
