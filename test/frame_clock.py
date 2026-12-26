"""Drive the actual Choreographer scheduling branches with a held presentation."""
from pathlib import Path
import tempfile, subprocess

src = (Path(__file__).resolve().parents[1]/"android/java/org/bloodlang/ui/BloodView.java").read_text()
def section(start, end):
    return src[src.index(start):src.index(end,src.index(start))]

# No Android APIs in this check. Replace only the worker submit and the draw itself.
clock = section("public void requestFrame()", "// Vote only")
start = section("private void drawFrame(long ns)", "int change = windowChange;")
finish = section("if (moving || (flags & FRAME) != 0) motion();", "            });")
java = """
class Clock {
    Clock clock = this;
    int frame, callbacks, draws, FRAME=1;
    boolean visible=true, ready=true, scheduled, pending, inFlight;
    Object vote = new Object();
    Object surfaceLive = new Object(), live = surfaceLive;
    long stamp, tickFinished;
    Clock scroll = this;
    int skipped;
    boolean fingerDown;
    Object getDisplay() { return null; }
    void refresh(Object display) {}
    void postFrameCallback(int frame) { if (++callbacks != 1) throw new AssertionError("duplicate callback"); }
    void motion() {}
    void tick(long when) {
        if (callbacks-- != 1) throw new AssertionError("missed vsync");
        drawFrame(when);
    }
    REQUEST
    START
        draws++;
        stamp=ns;
    }
    void complete(boolean moving, int flags) {
        inFlight=false;
        FINISH
    }
    public static void main(String[] args) {
        Clock c=new Clock();
        c.requestFrame(); c.requestFrame(); c.tick(10);
        c.tick(20); c.requestFrame(); c.tick(30);
        if(c.draws!=1) throw new AssertionError("overlapping draws");
        c.complete(false,0);
        if(c.draws!=1 || c.skipped!=2) throw new AssertionError("caught up after a late tick");
        c.tick(40);
        if(c.draws!=2 || c.stamp!=40) throw new AssertionError("lost pending input");

        // A callback queued on a busy main thread can arrive after completion.
        c.tickFinished=51;
        c.complete(true,0);
        c.tick(50);
        if(c.draws!=2 || c.skipped!=3) throw new AssertionError("used an expired refresh");
        c.tick(60);
        if(c.draws!=3 || c.stamp!=60) throw new AssertionError("lost glide");
        c.complete(false,0); c.tick(70);
        if(c.draws!=3 || c.callbacks!=0) throw new AssertionError("idle redraw");
        c.requestFrame(); c.tick(80); c.tick(90);
        c.visible=false; c.complete(false,1);
        if(c.draws!=4) throw new AssertionError("drew while hidden");
    }
}
""".replace("REQUEST",clock).replace("START",start).replace("FINISH",finish)
with tempfile.TemporaryDirectory() as d:
    f=Path(d)/"Clock.java"
    f.write_text(java)
    subprocess.run(["java",str(f)],check=True)
