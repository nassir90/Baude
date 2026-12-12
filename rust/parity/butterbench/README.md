# ButterBench: scroll smoothness, measured

The owner's bar: as you scroll, every pixel of the chat moves exactly as the input does, at any speed, through a
fling's slowing down, and through mouse-wheel notches, with no jump when older messages are read or drawn and no dropped
frame. ButterBench measures that in any head (GTK, GPUI, web) and judges every head the same way.

## The probe (each head has one)

A head's `butterbench:PROFILE` scene opens the chat. It starts as soon as the chat's first rows are drawn (a cold
start, as on first click) and scrolls it by the profile's input, one step per frame from the frame clock.
`scrollprobe:V:S` is `butterbench:steady:V:S`. The profiles, the same in every head (frontend-gtk's butterbench.rs):

| profile | input |
|---|---|
| `slow` | up at 300 px/s for 3 s, then down |
| `steady:V:S` | up at V px/s (1500) for S s (4), then down |
| `fast` | up at 4000 px/s for 2 s, then down |
| `varying:V:P:S` | speed swinging smoothly between ±V px/s through zero (2500), a whole swing every P s (3), for S s (9) |
| `fling:V:TAU:GAP:N` | flicks starting at V px/s (5000), each dying away as kinetic scrolling does (time constant 0.325 s), every 1.4 s: N (3) up, then N down |
| `wheel:PX:GAP:S` | mouse-wheel notches of PX (80) every GAP s (0.1) for S s (3), then back |

Each frame it writes, to `$BAUDE_SCROLL_PROBE` (a CSV):

    F,t_ms,dt_ms,input_px,value,upper,page,start/total[,layout_ms,paint_ms]
    R,t_ms,key,y,height

- `F`: the frame's time, its interval, the scroll asked for so far (up is negative), the scroller's value, the content
  height, the page height, and where what's drawn starts among the chat's blocks. Optionally, the last frame's layout
  and paint times, so the judge can say where a long frame went (layout, paint, or the rest: work between frames, or
  waiting on the screen). The graph's frame bars are split that way.
- `R`: one line per row in sight. `key` is the row's widget, the same until it's drawn again. Don't use an index: it
  shifts as older blocks come in. `y` is the row's top in the scroller.

The inertia profiles drive the input as kinetic scrolling would. The toolkit's own kinetic code, fed by real trackpad
events, isn't exercised: synthesizing those would move the pointer of whoever is using the machine.

## The judge

    python3 rust/parity/butterbench/analyze.py p.csv -o graph.png --title "…"   # matplotlib needed
    rust/parity/butterbench/run.sh <binary> <session> <out dir> [profiles]      # every profile, median of 3 runs

Scrolled up by d, every row in sight should move down by d. Each frame's error is the median of how far the rows
moved from that, so a jump shows as a spike and a stall as a long frame. A run passes only with:

- no frame's rows off by more than 2 px (frames at the top or at the end, where the scroll can't go on, are left out);
- p95 frame time of 20 ms or less;
- no frame over 50 ms;
- never stuck at the top while older messages exist;
- at least 30 frames (a covered window gets none on macOS: keep it in front), and no blind frame, where rows were in
  sight in both frames but none of them the same (every row drawn again, so a jump there couldn't be seen).

The graph shows three panels: content moved against the input, the per-frame error, and frame times. Orange lines
mark where more of the chat was drawn or read. Keep the probe's window in front: macOS slows a covered window to
30 fps or less, and every frame then reads 33 ms. Frame times swing with what else the machine is doing (the owner's own
app, builds), so `run.sh` reports each profile's median run.

## The case study: the Baude chat

The Baude chat (`78a442ad-58f9-44c9-8dda-5249e34611a1`) has many pictures and a real cold start: its host sends the
newest page first, and older pages come as it's scrolled up.

- Before scroll anchoring (`baude-cold/before-anchoring.png`, steady): the content jumped 140–412 px each time older
  rows went in, 781 px in all; p95 frame 33 ms, worst 67 ms.
- Now (`baude-cold/*.png`, `summary.md`): no row off by more than 1 px in any profile. Frame times still fail: p95
  17–33 ms, worst 50–117 ms. The stalls come in bursts about every 2 s, even with nothing loading. That's the next
  target.
