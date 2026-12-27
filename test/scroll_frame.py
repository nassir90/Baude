"""Check shell ordering against the page's actual scroll invalidation contract."""
from pathlib import Path
top = Path(__file__).resolve().parents[1]
def passes(tick, draw):
    # A scrolled page returns changed at the first fit. After drawing,
    # views.after fits it again and asks for a redraw only if still changed.
    lines = tick.splitlines()
    pending, draws = True, 0
    for line in lines:
        if 'views.ready(' in line:
            pending = False
        if draw in line:
            draws += 1
        if 'views.after(' in line:
            if not pending:
                break
            pending = False
    return draws

tick = (top / 'android/main.blood').read_text().split('if kind == ui.engine.EV_TICK {')[-1].split('s.surface.show(')[0]
assert passes(tick, 'step(mut s, handle)') == 1, 'Android draws the old chat position before applying scroll'
