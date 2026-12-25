# Run from the checkout root with the snapshot-enabled Record executable.
set -eu
sandbox=$(mktemp -d "${TMPDIR:-/tmp}/record-page.XXXXXXXX")
echo "$sandbox"
export HOME=$sandbox/home XDG_CONFIG_HOME=$sandbox/config XDG_DATA_HOME=$sandbox/data
export XDG_STATE_HOME=$sandbox/state XDG_CACHE_HOME=$sandbox/cache XDG_RUNTIME_DIR=$sandbox/run
export BAUDE_RUNTIME_DIR=$sandbox/r CLAUDE_CONFIG_DIR=$sandbox/claude
export BAUDE_LAUNCHERS=$sandbox/Applications BAUDE_BINS=$sandbox/bin
export KUBECONFIG=$sandbox/no-kubeconfig DOCKER_HOST=unix://$sandbox/no-docker.sock
export BAUDE_SSH=false BAUDE_MENU_BAR=0 BAUDE_UPDATE=0 BAUDE_GH= BAUDE_KEEP_FILING=0 BAUDE_SNAPSHOT_RENDER=1
# (on Linux: on the display it's given, xvfb-run's, not a Wayland session's)
unset WAYLAND_DISPLAY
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
for mode in ${PAGE_CASES:-view selection dark long links menu web mail tel rightlink after trailing restore routing typing reflow wheel wrap drag edit change proposal zoom1 zoom2 zoom3 anchor1 anchor2 anchor3}; do
    action=${mode%[123]}
    steps=${mode#"$action"}
    theme=light
    if test "$mode" = dark; then theme=dark; fi
    cp "$sandbox/baseline.json" "$RECORD_DATA/records.json"
    if test "$action" = anchor || test "$mode" = wheel; then
        python3 - <<'LONG'
import os,json,pathlib
p=pathlib.Path(os.environ["RECORD_DATA"])/'records.json'
data=json.loads(p.read_text())
data['records'][0]['pages']['Home'] += ''.join(f'\nStation {i} — Water levels are stable.' for i in range(100))
p.write_text(json.dumps(data))
LONG
    fi
    case "$mode" in long|links|web|mail|tel|rightlink|after|trailing|restore|typing|wrap)
        MODE=$mode python3 - <<'URL'
import os,json,pathlib
p=pathlib.Path(os.environ["RECORD_DATA"])/'records.json'
data=json.loads(p.read_text())
pages=data['records'][0]['pages']
if os.environ['MODE']=='links':
    pages['Maps']='North trail map'
    pages['Home']=pages['Home'].replace('| North |','| **Trail:** [[Work\\|日本]] [[Maps]] |').replace('| Valley |','| @Rain |')
elif os.environ['MODE']=='tel':
    pages['Home']=pages['Home'].replace('| North |','| [North](tel:+15550100) |')
elif os.environ['MODE']=='mail':
    pages['Home']=pages['Home'].replace('| North |','| [North](mailto:route@example.org) |')
elif os.environ['MODE'] in ('web','rightlink'):
    pages['Home']=pages['Home'].replace('| North |','| [North](https://example.org/map) |')
elif os.environ['MODE'] in ('typing','after','trailing','restore'):
    pages['Home']=pages['Home'].split('\n\nVisit')[0]
    if os.environ['MODE']=='trailing': pages['Home']+='\n'
elif os.environ['MODE']=='wrap':
    pages['Home']=pages['Home'].replace('| Valley |', '| Lower valley, past the old stone bridge and along the river on the east side of the northern trail |')
else:
    pages['Home']=pages['Home'].replace('| North |','| [North](https://example.org/'+'street/'*200+') |')
p.write_text(json.dumps(data))
URL
    ;;
    esac
    log="$sandbox/$mode.log"
    RECORD_PAGE_STEPS="$steps" RECORD_ACT="page-check-$action" "$1" --snapshot "$sandbox/$mode.png" --size 1100x720 --scene "$theme" --scene right-shut >"$log" 2>&1 || { tail "$log";exit 1; }
    grep "Page check passed $action" "$log" || { tail "$log"; exit 1; }
done
# Verify the painted result, independently of InputState's selection range.
if test -f "$sandbox/selection.png"; then
python3 - "$sandbox/selection.png" <<'PIXELS'
import subprocess,sys
data=subprocess.check_output(["ffmpeg","-v","error","-i",sys.argv[1],"-vf","scale=1100:720","-pix_fmt","rgb24","-f","rawvideo","-"])
# Find blue highlight runs in the note, between its title and the next heading.
bands=[]
for y in range(117,400):
    xs,blue=[],[]
    for x in range(250,660):
        i=(1100*y+x)*3
        r,g,b=data[i:i+3]
        blue.append(b-r>32 and g-r>12)
        # (three in a row: a letter's own edge can have one)
        if all(blue[-3:]) and len(blue)>2:
            xs.extend([x-2,x-1,x])
    if len(xs)<4:
        continue
    if not bands or bands[-1][1]+1<y:
        bands.append([y,y,min(xs),max(xs)])
    band=bands[-1]
    band[1]=y
    band[2]=min(band[2],min(xs))
    band[3]=max(band[3],max(xs))
# (a letter's edge has a blue row or two; where the lines are depends on the font)
bands=[b for b in bands if b[1]-b[0]>=6]
print("Painted selection bands",bands)
assert len(bands)==5, bands
heading,body,blank,first,last=bands
# The heading's # isn't drawn: its words start where the paragraph's do.
assert heading[1]-heading[0]>body[1]-body[0] and heading[2]==body[2]
assert blank[3]-blank[2]<10 and blank[2]==body[2]
assert first[2]==last[2] and 12<=first[2]-body[2]<=14
# ("Take the bridge" beside the whole of "The upper path is clear.")
assert .55<(last[3]-last[2])/(first[3]-first[2])<.72 and last[3]<first[3]<body[3]
for top,bottom,left,right in (first,last):
    ink=min(x for y in range(top,bottom+1) for x in range(left,right)
            if data[(1100*y+x)*3]<130)
    assert ink-left<=3, (left, ink)
PIXELS
fi
