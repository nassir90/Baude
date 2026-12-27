"""Drive the actual Choreographer scheduling branches with a held presentation."""
from pathlib import Path
import tempfile, subprocess

src = (Path(__file__).resolve().parents[1]/"android/java/org/bloodlang/ui/BloodView.java").read_text()
def section(start, end):
    return src[src.index(start):src.index(end,src.index(start))]

# No Android APIs in this check. Replace only the worker submit and the draw itself.
clock = section("public void requestFrame()", "// Vote only")
start = section("private long glideVsync;", "int change = windowChange;").replace("System.nanoTime()", "now")
finish = section("long slot = glideVsync;", "            });")
java = """
class Clock {
    Clock clock = this;
    int frame, callbacks, draws, FRAME=1;
    boolean visible=true, ready=true, scheduled, pending, inFlight;
    Object vote = new Object();
    Object surfaceLive = new Object(), live = surfaceLive;
    long stamp, tickFinished, now;
    long period() { return 10; }
    Clock scroll = this;
    int skipped;
    boolean fingerDown;
    Object getDisplay() { return null; }
    void refresh(Object display) {}
    void postFrameCallback(int frame) { if (++callbacks != 1) throw new AssertionError("duplicate callback"); }
    void motion() {}
    void tick(long when) {
        if (callbacks-- != 1) throw new AssertionError("missed vsync");
        now=Math.max(now,when);
        drawFrame(when);
    }
    REQUEST
    START
        draws++;
        stamp=ns;
    }
    boolean spring;
    void complete(boolean moving, int flags) {
        inFlight=false;
        FINISH
    }
    public static void main(String[] args) {
        Clock bounce=new Clock();
        bounce.requestFrame(); bounce.tick(10);
        bounce.spring=true; bounce.complete(false,0); bounce.tick(20);
        if(bounce.draws!=2) throw new AssertionError("spring stopped early");
        bounce.spring=false; bounce.complete(false,0); bounce.tick(30);
        if(bounce.draws!=2 || bounce.callbacks!=0) throw new AssertionError("spring never slept");
        Clock c=new Clock();
        c.requestFrame(); c.requestFrame(); c.tick(10);
        c.tick(20); c.requestFrame(); c.tick(30);
        if(c.draws!=1) throw new AssertionError("overlapping draws");
        c.complete(false,0);
        if(c.draws!=1 || c.skipped!=2) throw new AssertionError("caught up after a late tick");
        c.tick(40);
        if(c.draws!=2 || c.stamp!=40) throw new AssertionError("lost pending input");

        // A callback queued on a busy main thread can arrive after completion.
        c.fingerDown=true;
        c.tickFinished=51;
        c.complete(true,0);
        c.tick(50);
        if(c.draws!=2 || c.skipped!=3) throw new AssertionError("used an expired refresh");
        c.fingerDown=false;
        c.tick(60);
        if(c.draws!=3 || c.stamp!=60) throw new AssertionError("lost glide");
        c.complete(false,0); c.tick(70);
        if(c.draws!=3 || c.callbacks!=0) throw new AssertionError("idle redraw");
        c.requestFrame(); c.tick(80); c.tick(90);
        c.visible=false; c.complete(false,1);
        if(c.draws!=4) throw new AssertionError("drew while hidden");

        // The worker is presenting as the callback runs. Reuse its original
        // timestamp only if we can still complete the handoff within this slot.
        c=new Clock();
        c.requestFrame(); c.tick(10); c.complete(true,0);
        c.tick(20); c.tick(30);
        if(c.draws!=2) throw new AssertionError("overlap during glide");
        c.now=c.tickFinished=33;
        c.complete(true,0);
        if(c.draws!=3 || c.stamp!=30 || c.skipped!=0) throw new AssertionError("lost current slot");
        c.tick(40); c.tick(50);
        c.now=c.tickFinished=53;
        c.complete(true,0);
        if(c.draws!=4 || c.stamp!=50 || c.skipped!=1) throw new AssertionError("replayed a backlog");
        c.tick(60);
        c.now=c.tickFinished=70;
        c.complete(true,0);
        if(c.draws!=4 || c.skipped!=2) throw new AssertionError("replayed an expired slot");
        c.now=73; c.tick(70);
        if(c.draws!=5 || c.stamp!=70) throw new AssertionError("missed delayed callback");
        c.tick(80); c.fingerDown=true; c.now=c.tickFinished=82;
        c.complete(true,0);
        if(c.draws!=5 || c.skipped!=3) throw new AssertionError("replayed into a drag");
        c.tick(90); c.complete(false,0); c.tick(100);
        if(c.draws!=6 || c.callbacks!=0) throw new AssertionError("left a callback");
    }
}
""".replace("REQUEST",clock).replace("START",start).replace("FINISH",finish)
with tempfile.TemporaryDirectory() as d:
    f=Path(d)/"Clock.java"
    f.write_text(java)
    subprocess.run(["java",str(f)],check=True)
