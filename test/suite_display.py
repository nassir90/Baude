"""SSH-like Linux host, with a desktop which changes while it serves."""
import contextlib, os, shutil, sys
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
import rig
from harness_test import until

if not rig.MAC:
    # Give the fixture a real, private X server when available. Only the test
    # driver knows its address until it appears in the simulated user manager.
    private='--private-x11' in sys.argv
    if not private and shutil.which('xvfb-run') and shutil.which('xdpyinfo'):
        os.execvp('xvfb-run',['xvfb-run','-a','-n','180','-s','-screen 0 800x600x24 -nolisten tcp',
                               sys.executable,'-I',__file__,'--private-x11'])
    r=rig.Rig(f'display{os.getpid()}')
    try:
        rig.DEAD.update(DISPLAY='',WAYLAND_DISPLAY='',XAUTHORITY='',BAUDE_MULTIPLEX_BIN='/missing')
        r.up(small=True,server=False,owner=os.getpid())
        home=r.root/'home'
        bins=r.root/'bin'
        def script(name,body):
            p=bins/name
            assert not p.exists() and not p.is_symlink()
            p.write_text('#!/bin/sh\n'+body+'\n')
            p.chmod(0o755)
        script('systemctl','[ "$*" = "--user show-environment" ] || exit 1\ncat "$HOME/desktop"')
        script('multiplex-blood','if [ -f "$HOME/probe" ]; then xdpyinfo >/dev/null || exit 2; fi\nprintf "%s|%s|%s|%s" "$DISPLAY" "$WAYLAND_DISPLAY" "$XAUTHORITY" "$OTHER" > "$HOME/seen"\nexit 1')
        script('display-browser','printf "%s|%s|%s" "$DISPLAY" "$WAYLAND_DISPLAY" "$XAUTHORITY" > "$HOME/browser"')
        def check(h,want):
            seen=home/'seen'
            seen.unlink(missing_ok=True)
            try: h.ask('multiplex',bot=dict(id='test-bot'),call=dict(op='open'))
            except RuntimeError as err: assert seen.exists(),err
            assert seen.read_text()==want,seen.read_text()
        def ready():
            try: return r.host()
            except OSError: return None
        r.stop('workshop')
        rig.DEAD.update(BAUDE_EMISSION_BLOOD_BIN=str(bins/'display-browser'))
        r.start('workshop')
        with contextlib.closing(until(ready,'started')) as h:
            check(h,'|||')
            (home/'desktop').write_text("DISPLAY=:17\nWAYLAND_DISPLAY=wayland-7\nXAUTHORITY='/tmp/an auth=file'\nOTHER=ignored\n")
            check(h,':17|wayland-7|/tmp/an auth=file|')
            assert h.ask('browser_open')['started']
            until(lambda:(home/'browser').exists(),'browser launch')
            assert (home/'browser').read_text()==':17|wayland-7|/tmp/an auth=file'
            (home/'desktop').write_text('DISPLAY=:42\nXAUTHORITY=/tmp/auth\nOTHER=$(touch "$HOME/unwanted")\n')
            check(h,':42||/tmp/auth|')
            assert not (home/'unwanted').exists()
            if private:
                display,auth=os.environ['DISPLAY'],os.environ['XAUTHORITY']
                (home/'desktop').write_text(f'DISPLAY={display}\nXAUTHORITY={auth}\n')
                (home/'probe').touch()
                check(h,f'{display}||{auth}|')
                (home/'probe').unlink()
                (home/'desktop').write_text('DISPLAY=:42\nXAUTHORITY=/tmp/auth\n')
                print('connected to the private X server')
        r.stop('workshop')
        rig.DEAD.update(DISPLAY=':9')
        r.start('workshop')
        with contextlib.closing(until(ready,'restarted')) as h:
            check(h,':9||/tmp/auth|')
        print('headless, late desktop, changed desktop, inherited display and allowlist passed')
    finally:
        r.down()
