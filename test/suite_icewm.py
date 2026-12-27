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
    # Build just the same XCB function that runs at app startup. No application
    # state or real display is used. The first instance is an xmessage window.
    src=Path('desktop/linux/icon.c').read_text()
    fixture=Path('.tmp/raise').resolve()
    fixture.mkdir(parents=True,exist_ok=True)
    (fixture/'workspace.blood').write_text('Workspace { members: ["probe"] }')
    probe=fixture/'probe'
    probe.mkdir(exist_ok=True)
    (probe/'package.blood').write_text('''Package {
    name: "probe"
    entry: "probe.main"
    ffi: Ffi {
        symbols: ["probe_activate"]
        linux: Link { c_sources: ["raise.c"], libs: ["xcb"] }
    }
}''')
    (probe/'main.blood').write_text('''namespace probe
extern service X { fn activate() -> u32 = "probe_activate"; }
pub fn main() -> u8 { provide { X } { if X.activate() == 1 { 0 } else { 1 } } }
''')
    (probe/'raise.c').write_text('''#include <xcb/xcb.h>
#include <stdlib.h>
#include <stdbool.h>
#include <string.h>
static const char *app_id(void) { return "record-blood"; }
''' + src[src.index('static xcb_atom_t atom'):src.index('// Our windows')] +
        src[src.index('bool activate_existing(void)'):] +
        '\nuint32_t probe_activate(void) { return activate_existing(); }\n')
    subprocess.run([Path('sandboxed-blood').resolve(),'build','probe','-o',fixture/'probe-app'],cwd=fixture,check=True)
    app = data/'record-blood/current/bin/record-blood'
    app.unlink()
    app.symlink_to(fixture/'probe-app')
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
