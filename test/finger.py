"""Drive real touch handling through catches, release, cancellation and another tap."""
from pathlib import Path
import subprocess, tempfile

top = Path(__file__).resolve().parents[1]
src = (top / "android/java/org/bloodlang/ui/BloodView.java").read_text()
def section(start,end):
    return src[src.index(start):src.index(end,src.index(start))]
java="""
class Trial {
    static final int MOVE=3, DOWN=4, UP=5, SCROLL=6, BLUR=12, BEGAN=2, CHANGED=3, ENDED=5, CANCELLED=6, PRECISE=0, RIGHT=1<<16;
    static class FrameVote {}
    static class MotionEvent {
        static final int ACTION_DOWN=0, ACTION_MOVE=2, ACTION_UP=1, ACTION_CANCEL=3, ACTION_POINTER_DOWN=5;
        int action; float x,y;
        long time; long getEventTime(){return time;}
        float getX(){return x;}
        float getY(){return y;}
        int getActionMasked(){return action;}
        int getPointerCount(){return 1;}
    }
    static class ViewConfiguration {
        static int getLongPressTimeout(){return 500;}
        static float getScrollFriction(){return .015f;}
        int getScaledTouchSlop(){return 21;}
        int getScaledMinimumFlingVelocity(){return 131;}
        int getScaledMaximumFlingVelocity(){return 21000;}
    }
    static class VelocityTracker {
        static int count; static float v;
        static VelocityTracker obtain(){return new VelocityTracker();}
        void addMovement(MotionEvent e){count++;}
        void computeCurrentVelocity(int units,int max){}
        float getXVelocity(){return 0;}
        float getYVelocity(){return v;}
        void recycle(){}
    }
    static class Handler {
        int holds;
        void postDelayed(Object o,int d){holds++;}
        void removeCallbacks(Object o){holds=0;}
    }
    Handler worker=new Handler();
    static class Ahead {void cancel(){}}
    Ahead ahead=new Ahead();
    Trial hints=this,scroll=this,fling=this,editor=this,box=this;
    ViewConfiguration config=new ViewConfiguration();
    VelocityTracker velocity;
    boolean scrolling,scrubbing,moved,dragging,holding,picking,inBox,capture,finished;
    float x,y,fromX,fromY,density=3.15f,span;
    int across;
    long stamp;
    int flingX,flingY,clicks,travel,started,changes,ends,cancels;
    long downAt;
    Object longPress;
    boolean isFinished(){return finished;}
    void cancel(){finished=true;}
    void stop(){} void finish(){}
    Object getContext(){return this;}
    long period(){return 8333333;}
    void start(Object o,long p){}
    void start(long t,float a,float b,float d,float f){finished=false;}
    void down(long t,FrameVote v){}
    void move(long t,float dy,float dx){}
    boolean unseen(){return false;}
    boolean contains(int a,int b){return false;}
    void send(int kind,int mods,int a,int b,long t,Object data){
        if(kind==UP) clicks++;
        if(kind==DOWN) scrubbing=capture;
        if(kind==SCROLL){
            travel+=b; across+=a;
            if(((mods>>16)&7)==BEGAN || ((mods>>16)&7)==CHANGED) stamp=t;
            switch((mods>>16)&7){
                case BEGAN:started++;break;
                case CHANGED:changes++;break;
                case ENDED:ends++;break;
                case CANCELLED:cancels++;break;
            }
        }
    }
    void post(Runnable r){}
    void raise(){} void requestFrame(){}
    void flick(MotionEvent e,int vx,int vy,long ns){}
    void pinch(MotionEvent e,long ns){}
    DP
    METHODS
    long clock;
    void touch(int action,float at){touch(action,0,at);}
    void touch(int action,float cx,float cy){
        MotionEvent e=new MotionEvent();
        e.time=++clock; e.action=action; e.x=cx; e.y=cy;
        handleTouch(e,null);
    }
    public static void main(String[] args) {
        Trial t;
        for(int dir:new int[]{1,-1}){
            t=new Trial(); t.finished=true;
            t.touch(0,0);
            t.touch(2,21*dir);
            assert t.started==0;
            t.touch(2,24*dir);
            assert t.started==1 && t.travel==t.dp(3*dir) && t.stamp==3000000;
            for(int i=1;i<=200;i++) t.touch(2,(24+i)*dir);
            
            assert t.travel==t.dp(203*dir) && t.changes==200 && t.stamp==203000000;
            t.touch(2,21*dir);t.touch(1,21*dir);
            assert t.travel==0 && t.ends==1;
        }
        t=new Trial();t.finished=true;
        t.touch(0,0); t.touch(2,18,24);t.touch(2,30,40);t.touch(2,18,24);t.touch(1,18,24);
        assert t.started==1 && t.changes==2 && t.stamp==4000000;
        assert t.across==t.dp(5.4f) && t.travel==t.dp(7.2f);

        t=new Trial();
        t.touch(0,0);
        int holds=t.worker.holds;
        t.touch(1,0);
        assert holds==0 && t.clicks==0 && t.started==1 && t.ends==1;
        t.touch(0,0); t.touch(1,0);
        assert t.clicks==1;
        t=new Trial(); t.touch(0,0);t.touch(2,1);t.touch(1,1);
        assert t.travel==t.dp(1) && t.started==1 && t.ends==1 && t.clicks==0;
        t=new Trial(); t.capture=true; t.touch(0,0);t.touch(2,36);t.touch(1,36);
        assert t.clicks==1 && t.started==0;
        t=new Trial(); t.finished=true;
        VelocityTracker.count=0;
        t.touch(0,0);t.touch(2,25);t.touch(2,29);t.touch(2,36);t.touch(3,36);
        assert t.travel==t.dp(15) && t.started==1 && t.cancels==1 && t.changes==2;
        assert VelocityTracker.count==5;
        for(float speed:new float[]{0,1,-1,2,-2,100,-100,132,4000}){
            t=new Trial(); t.finished=true;
            VelocityTracker.v=speed;
            t.touch(0,0); t.touch(2,36); t.touch(1,36);
            assert t.finished==(Math.abs(speed)<=1);
        }
    }
}
"""
dp = next(line for line in src.splitlines() if "private int dp(float" in line)
methods = section("private void cancelTouch(", "private void advanceFling(")
methods += section("private void handleTouch(", "@Override public boolean onHoverEvent")
java = java.replace("DP", dp).replace("METHODS", methods)
with tempfile.TemporaryDirectory() as d:
    p=Path(d)/'Trial.java'
    p.write_text(java)
    subprocess.run(['java','-ea',str(p)],check=True)

# The same physical speed and density as the external motion probe.
with tempfile.TemporaryDirectory() as folder:
    subprocess.run(["javac", "-d", folder, top/"android/java/org/bloodlang/ui/Glide.java",
                    top/"test/motion/GlideTest.java"],check=True)
    subprocess.run(["java", "-ea", "-cp", folder, "org.bloodlang.ui.GlideTest"],check=True)
