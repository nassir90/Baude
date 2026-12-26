"""Check the real Android motion vote against a window preferring 60 Hz."""
import subprocess, tempfile
from pathlib import Path

src = (Path(__file__).resolve().parents[1]/"android/java/org/bloodlang/ui/FrameVote.java").read_text()
with tempfile.TemporaryDirectory() as d:
    p = Path(d)/"Trial.java"
    p.write_text("""
class Trial {
    public static void main(String[] args) {
        View view = new View();
        Surface surface = new Surface();
        Display d = new Display();
        Window w = view.activity.w;
        FrameVote v = new FrameVote(view,surface,d);
        assert java.util.Arrays.equals(v.modes,new int[]{60,144,120});
        assert v.valid && v.hz==120 && surface.hz==120;
        assert w.p.preferredDisplayModeId==3 && w.p.preferredRefreshRate==0;
        assert view.rate==View.REQUESTED_FRAME_RATE_CATEGORY_HIGH;
        surface.ok=false;
        v.clear(view,surface);
        assert w.writes==2 && w.p.preferredDisplayModeId==0 && w.p.preferredRefreshRate==60;
        assert Float.isNaN(view.rate);
        Build.VERSION.SDK_INT=34;
        d.modes=new Display.Mode[]{new Display.Mode(0,1080,120)};
        v=new FrameVote(view,surface,d);
        assert !v.valid && w.p.preferredDisplayModeId==0 && w.p.preferredRefreshRate==120;
        assert Float.isNaN(view.rate);
        v.clear(view,surface);
        surface.ok=true;
        v=new FrameVote(view,surface,d);
        v.clear(view,surface);
        assert surface.hz==0 && w.p.preferredRefreshRate==60;
    }
}
class Build { static class VERSION { static int SDK_INT=35; } }
class View {
    static final float REQUESTED_FRAME_RATE_CATEGORY_HIGH=-4;
    float rate=Float.NaN;
    Activity activity=new Activity();
    Activity getContext(){return activity;}
    float getRequestedFrameRate(){return rate;}
    void setRequestedFrameRate(float f){rate=f;}
}
class Activity { Window w=new Window(); Window getWindow(){return w;} }
class WindowManager {
    static class LayoutParams { int preferredDisplayModeId; float preferredRefreshRate=60; }
}
class Window {
    WindowManager.LayoutParams p=new WindowManager.LayoutParams();
    int writes;
    WindowManager.LayoutParams getAttributes(){return p;}
    void setAttributes(WindowManager.LayoutParams params){writes++; p=params;}
}
class Surface {
    static final int FRAME_RATE_COMPATIBILITY_DEFAULT=0;
    boolean ok=true;
    float hz;
    boolean isValid(){return ok;}
    void setFrameRate(float f,int compat){assert ok && compat==0; hz=f;}
}
class Display {
    record Mode(int getModeId, int getPhysicalWidth, float getRefreshRate) {
        int getPhysicalHeight(){return 2400;}
    }
    Mode here=new Mode(1,1080,60);
    Mode[] modes={here,new Mode(2,1440,144),new Mode(3,1080,120)};
    Mode getMode(){return here;}
    Mode[] getSupportedModes(){return modes;}
}
""" + src[src.index("final class FrameVote"):])
    subprocess.run(["java","-ea",str(p)],check=True)
