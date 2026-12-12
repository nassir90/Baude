# Scroll smoothness, measured

The owner's bar: as you scroll, every pixel of the chat should move exactly as the wheel does, with no jump when older
messages are read or drawn, and no dropped frame. This suite measures that in any head (GTK, GPUI, web) and judges it
the same way.

## The probe (each head has one)

A head's `scrollprobe:PX_PER_S:SECONDS` scene opens the chat, starts as soon as its first rows are drawn (a cold start,
as on first click), and scrolls it up at that steady speed for that long, then back down as long. It takes one step
per frame from the frame clock: the ideal wheel. Each frame it writes, to `$BAUDE_SCROLL_PROBE` (a CSV):

    F,t_ms,dt_ms,input_px,value,upper,page,start/total
    R,t_ms,key,y,height

- `F`: the frame's time, its interval, the scroll asked for so far (up is negative), the scroller's value, the content
  height, the page height, and where what's drawn starts among the chat's blocks.
- `R`: one line per row in sight. `key` is the row's widget, the same until it's drawn again. Don't use an index: it
  shifts as older blocks come in. `y` is the row's top in the scroller.

GTK: `BAUDE_SCROLL_PROBE=/tmp/p.csv frontend-gtk --session <id> --scene scrollprobe:1500:4 --snapshot /tmp/x.png`

## The judge

    python3 rust/parity/scroll/analyze.py /tmp/p.csv -o graph.png --title "…"   # matplotlib needed

Scrolled up by d, every row in sight should move down by d. Each frame's error is the median of how far the rows
moved from that, so a jump shows as a spike and a stall as a long frame. It passes only with:

- no frame's rows off by more than 2 px (frames at the top or at the end, where the scroll can't go on, are left out);
- p95 frame time of 20 ms or less;
- no frame over 50 ms;
- never stuck at the top while older messages exist.

The graph shows three panels: content moved against the input, the per-frame error, and frame times. Orange lines
mark where more of the chat was drawn or read.

## The case study

The Baude chat (`78a442ad-58f9-44c9-8dda-5249e34611a1`) has many pictures and a real cold start: its host sends the
newest page first, and older pages come as it's scrolled up.

- Before (`baude-cold-before.png`): the content jumped 140–412 px each time older rows went in, 781 px in all. Frames
  stalled up to 67 ms, and plain scrolling dropped a frame every few tenths of a second (p95 33 ms).
- After scroll anchoring (`baude-cold-after.png`): no jumps (worst 1 px), p95 16.8 ms. Still failing: loads cost one
  dropped frame (33 ms), and a large picture's first paint took 83 ms. Those are the next targets.
