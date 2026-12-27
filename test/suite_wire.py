"""BAUDE_DAEMON=$PWD/.tmp/baude-daemon python3 -I test/suite_wire.py"""
import os, sys, contextlib
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
import rig
rig.DEAD['BAUDE_SUITE_TEST']='1'
r=rig.Rig(f'suite{os.getpid()}')
try:
    r.up(small=True,owner=os.getpid())
    with contextlib.closing(r.host()) as h:
        a=h.ask('suite',action='list')
        assert 'suite-engine' not in a['parts'] and not a['automatic'] and 'record-blood absent' in a['parts'], a
        assert h.ask('suite',action='automatic',automatic=True)['automatic']
        assert not h.ask('suite',action='automatic',automatic=False)['automatic']
        for fields in [dict(action='remove',part='host-blood'),dict(action='_swap'),dict(action='remove',part='../file')]:
            try: h.ask('suite',**fields)
            except RuntimeError: pass
            else: raise AssertionError(fields)
        print('suite wire passed')
finally:
    r.down()
