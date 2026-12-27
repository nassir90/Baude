"""Private Xvfb and IceWM, using the engine's exact menu repair script."""
from pathlib import Path
import json, os, subprocess, tempfile, time
script = Path('daemon/suite.blood').read_text().split('const SUITE_SH: str = r##"',1)[1].split('"##',1)[0]
with tempfile.TemporaryDirectory() as d:
    home = Path(d)
    bins = home/'.local/bin'
    bins.mkdir(parents=True)
    env = dict(PATH='/usr/bin:/bin',HOME=d,XDG_DATA_HOME=d+'/.local/share',XDG_CONFIG_HOME=d+'/.config',
               XDG_CACHE_HOME=d+'/.cache',XDG_RUNTIME_DIR=d,LANG='C.UTF-8')
    data = home/'.local/share/baude-blood'
    for name in ['record','multiplex','baude']:
        part = name+'-blood'
        root = data/part
        (root/'1.0/bin').mkdir(parents=True)
        (root/'current').symlink_to('1.0')
        (root/'managed').write_text('1.0')
        (root/'current/release.json').write_text(json.dumps(dict(release='1.0')))
        (root/'current/bin'/part).symlink_to('/bin/true')
        (bins/name).write_text('#!/bin/sh\n# baude: '+name+'\nexit 12\n')
        subprocess.run(['/bin/sh','-ec',script,'suite','install',part,'','1.0','0','','/bin/true',bins],env=env,check=True)
        assert (bins/(name+'.before-baude')).exists()
    for part in ['host-blood','emission-blood']:
        alias = bins/('baude-headless' if part == 'host-blood' else 'emission')
        alias.write_text('leave me alone')
        subprocess.run(['/bin/sh','-ec',script,'suite','list',part,'','','0','','/bin/true',bins],env=env,check=True)
        assert alias.read_text()=='leave me alone'
    app = data/'multiplex-blood/current/bin/multiplex-blood'
    app.unlink()
    app.write_text('#!/bin/sh\ntest -n "$DISPLAY" && test "$1" = --empty\n')
    app.chmod(0o755)
    subprocess.run([bins/'multiplex','--empty'],env=env,check=True)
    run = """set -eu
icewm > "$HOME/log" 2>&1 &
wm=$!
trap 'kill "$wm" 2>/dev/null || :; wait "$wm" || :' EXIT
sleep 2
kill -0 "$wm"
xmessage -name record-blood first &
one=$!
sleep 1
xmessage -name other second &
two=$!
sleep 1
wanted=$(icesh -a -c record-blood id)
test -n "$wanted"
test "$(icesh -f id)" != "$wanted"
"$HOME/.local/bin/record"
sleep 1
test "$(icesh -f id)" = "$wanted"
kill "$one" "$two"
wait "$one" || :
wait "$two" || :
icewm-menu-fdo
"""
    menu = subprocess.check_output(['xvfb-run','-a','sh','-c',run],env=env,text=True)
    section = menu.split('menu "Development"',1)[1].split('\n}',1)[0]
    for name in ['Record','Baude','Multiplex']:
        assert name+' Blood' in section, name
    print('Private IceWM Development menu passed')
