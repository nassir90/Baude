"""Drive the worker's post-present callback with a fake FIFO and surface."""
from pathlib import Path
import tempfile, subprocess

src = (Path(__file__).resolve().parents[1]/"android/java/org/bloodlang/ui/BloodView.java").read_text()
ahead = src[src.index("private final Ahead ahead"):src.index("private void endFrame(")]
java = """
import java.util.ArrayDeque;
class Trial {
    static class Handler {
        ArrayDeque<Runnable> tasks=new ArrayDeque<>();
        void post(Runnable r) { tasks.add(r); }
        void removeCallbacks(Runnable r) { tasks.remove(r); }
        void drain() { while (!tasks.isEmpty()) tasks.remove().run(); }
    }
    static final int LIVE=0, BUSY=1, AHEAD=267;
    static long now;
    Handler worker=new Handler();
    Trial scroll=this;
    boolean visible=true, ready=true, configured=true, reduced;
    int windowChange, runs, skipped, completed;
    long token, cost=3_000_000;
    long period(){ return 8_333_333; }
    void ahead(long elapsed,boolean late) {
        if (elapsed==0) skipped++;
        else {
            assert elapsed==cost && !late;
            completed++;
        }
    }
    void event(long handle,int kind,int mods,int a,int b,long ns,byte[] data,boolean[] surface,boolean reduced) {
        assert kind==267 && ns==now && surface[BUSY] && surface[LIVE];
        assert now==4_300_000;
        runs++;
        now+=cost;
    }
    void finishGpuWork(boolean[] surface){ surface[BUSY]=false; }
    CALLBACK
    void exercise() {
        boolean[] live={true,false};
        now=3_900_000;
        worker.post(() -> now+=400_000);
        ahead.request(worker,live,0,0);
        worker.drain();
        assert runs==1 && completed==1 && !live[BUSY];
        // The extra 0.1 ms of work leaves less than a full slice.
        now=4_000_000;
        worker.post(() -> now+=400_000);
        ahead.request(worker,live,0,0);
        worker.drain();
        assert skipped==1;
        now=0;
        ahead.request(worker,live,0,0);
        ahead.cancel();
        assert worker.tasks.isEmpty();
        ahead.request(worker,live,0,0);
        windowChange++;
        worker.drain();
        ahead.request(worker,live,1,0);
        live[LIVE]=false;
        worker.drain();
        assert runs==1 && skipped==1 && !live[BUSY];
    }
    public static void main(String[] args) { new Trial().exercise(); }
}
""".replace("CALLBACK",ahead.replace("System.nanoTime()", "Trial.now"))
with tempfile.TemporaryDirectory() as d:
    f=Path(d)/"Trial.java"
    f.write_text(java)
    subprocess.run(["java","-ea",str(f)],check=True)
