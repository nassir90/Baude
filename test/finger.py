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
    java.awt.Point editorTap;
    static class Build { static class VERSION { static int SDK_INT=35; } }
    boolean reduced;
    int side;
    float stretch;
    int edge(float[] r,float amount){
        if(r!=null){ r[0]=0;r[1]=0;r[2]=1080;r[3]=1900; }
        else stretch=amount;
        return side;
    }
    static class MotionEvent {
        static final int ACTION_DOWN=0, ACTION_MOVE=2, ACTION_UP=1, ACTION_CANCEL=3, ACTION_POINTER_DOWN=5;
        int action; float x,y;
        float[] history={};
        int getHistorySize(){return history.length;}
        long getHistoricalEventTime(int i){return time-(history.length-i)*10;}
        float getHistoricalX(int i){return 0;}
        float getHistoricalY(int i){return history[i];}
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
    final FingerVelocity velocity=new FingerVelocity();
    boolean tracking;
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
    void send(int kind,int mods,int a,int b,long t,byte[] data){
        dispatch(worker,kind,mods,a,b,t,data);
    }
    int deliver(Handler owner,int kind,int mods,int a,int b,long t,byte[] data,boolean schedule){
        if(!schedule) assert kind==SCROLL && (mods>>16==BEGAN || mods>>16==CHANGED);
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
        return 0;
    }
    void post(Runnable r){}
    void raise(){} void requestFrame(){}
    void flick(MotionEvent e,int vx,int vy,long ns){}
    int PINCH, centerX, centerY;
    void panPicture(int dx,int dy,long ns){}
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
            t=new Trial(); t.finished=true; t.side=dir;
            t.touch(0,400,700); t.touch(2,400,700+dir*121);
            t.flushDrag(t.worker);
            assert t.travel==0 && t.drawEdge() && dir*t.stretch>0;
            t.touch(2,400,700+dir*51); t.flushDrag(t.worker);
            assert t.travel==0;
            t.touch(2,400,700-dir*19); t.flushDrag(t.worker);
            assert Math.abs(t.travel-t.dp(-40*dir))<=1;
            assert t.drawEdge() && t.stretch==0 && !t.drawEdge();
            t=new Trial(); t.finished=true; t.reduced=true; t.side=dir;
            t.touch(0,400,700); t.touch(2,400,700+dir*121); t.flushDrag(t.worker);
            assert t.pull==null && !t.drawEdge();
        }
        for(int dir:new int[]{1,-1}){
            t=new Trial(); t.finished=true;
            t.touch(0,0);
            t.touch(2,21*dir);
            assert t.started==0;
            t.touch(2,24*dir);
            t.flushDrag(t.worker);
            assert t.started==1 && t.travel==t.dp(3*dir) && t.stamp==3000000;
            for(int i=1;i<=200;i++) t.touch(2,(24+i)*dir);
            t.flushDrag(t.worker);
            t.flushDrag(t.worker);
            assert t.travel==t.dp(203*dir) && t.changes==1 && t.stamp==203000000;
            t.touch(2,21*dir);t.touch(1,21*dir);
            assert t.travel==0 && t.ends==1;
        }
        for(int dir:new int[]{1,-1}){
            t=new Trial();t.finished=true;
            t.touch(0,0); t.touch(2,16,dir*18);
            assert !t.scrolling;
            t.touch(2,18,dir*24); t.touch(2,30,dir*40); t.touch(2,18,dir*24); t.touch(1,18,dir*24);
            assert t.started==1 && t.changes==0 && t.stamp==5000000;
            assert t.across==0 && t.travel==t.dp(3*dir);
            t=new Trial();t.finished=true;
            t.touch(0,0); t.touch(2,dir*24,18); t.touch(1,dir*24,18);
            assert t.across==t.dp(dir*7.2f) && t.travel==t.dp(5.4f);
        }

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
        t.touch(0,0);t.touch(2,25);t.touch(2,29);t.touch(2,36);t.touch(3,36);
        assert t.travel==t.dp(15) && t.started==1 && t.cancels==1 && t.changes==0;
        assert !t.tracking && t.dragPhase==0;
        t=new Trial(); t.finished=true;
        t.touch(0,0); t.touch(2,25); t.touch(2,28);
        assert t.started==0;
        t.send(BLUR,0,0,0,4000000,null);
        assert t.started==1 && t.travel==t.dp(28)-t.dp(21) && t.stamp==3000000;
        t.touch(2,36); t.touch(1,36);
        assert t.changes==1 && t.ends==1 && t.travel==t.dp(15);
        for(float speed:new float[]{0,.9f,-.9f,1.1f,-1.1f,2,-2,100,-100,132,4000}){
            t=new Trial(); t.finished=true;
            t.touch(0,0);
            t.clock=199; t.touch(2,32);
            t.clock=219; t.touch(2,32+speed*.02f);
            t.clock=239; t.touch(2,32+speed*.04f);
            t.clock=244; t.touch(1,500);
            assert t.finished==(Math.abs(speed)<=1);
            assert Math.abs(t.velocity.vy-speed)<.01f;
        }
        // Exactly three useful points, two batched. Neither the pre-slop
        // move nor the position on release may influence the estimate.
        for(int rest:new int[]{40,41}){
            t=new Trial(); t.finished=true;
            t.touch(0,0);
            t.clock=99; t.touch(2,5);
            MotionEvent e=new MotionEvent();
            e.time=130; e.action=2; e.history=new float[]{30,40}; e.y=50;
            t.handleTouch(e,null);
            t.clock=129+rest; t.touch(1,700);
            assert t.velocity.vy==(rest==40?1000:0);
        }
        FingerVelocity v=new FingerVelocity();
        v.start(0,0,0); v.add(10,-300,400); v.add(20,-600,800);
        v.finish(21,21000);
        assert v.vx==-21000 && v.vy==21000;
        v.add(61,1,1); v.finish(61,21000);
        assert v.vx==0 && v.vy==0;
        v.start(0,0,0);
        for(int i=1;i<=30;i++) v.add(i,i,i*i);
        v.finish(30,100000);
        assert v.vx==1000 && v.vy==60000;
        v.start(0,0,0); v.add(1,1,1); v.add(1,1,1); v.finish(1,21000);
        assert v.vx==0 && v.vy==0;
    }
}
"""
java += (top/"android/java/org/bloodlang/ui/FingerVelocity.java").read_text().split("package org.bloodlang.ui;",1)[1]
java += """
class RenderNode {
    int w,h;
    RenderNode(String name){}
    int getWidth(){return w;} int getHeight(){return h;}
    void setPosition(int x,int y,int width,int height){w=width;h=height;}
    Object beginRecording(){return this;} void endRecording(){}
}
class EdgeEffect {
    float distance;
    EdgeEffect(Object context){}
    void setSize(int w,int h){}
    void finish(){distance=0;} boolean isFinished(){return distance==0;}
    void onRelease(){} void onAbsorb(int speed){}
    float getDistance(){return distance;}
    float onPullDistance(float delta,float x){
        float before=distance; distance=Math.max(0,Math.min(1,distance+delta));return distance-before;
    }
    void draw(Object canvas){}
}
"""
edge=(top/"android/java/org/bloodlang/ui/EdgePull.java").read_text()
java += edge[edge.index("final class EdgePull"):].replace("Context context","Object context")
dp = next(line for line in src.splitlines() if "private int dp(float" in line)
methods = section("private boolean picturePan", "private final FingerVelocity velocity")
methods += section("private int dispatch(", "private int deliver(")
methods += section("private void cancelTouch(", "private void advanceFling(")
methods += section("private void handleTouch(", "@Override public boolean onHoverEvent").replace("android.graphics.Point", "java.awt.Point")
java = java.replace("DP", dp).replace("METHODS", methods)
with tempfile.TemporaryDirectory() as d:
    p=Path(d)/'Trial.java'
    p.write_text(java)
    subprocess.run(['java','-ea',str(p)],check=True)

# The same physical speed and density as the external motion probe.
with tempfile.TemporaryDirectory() as folder:
    subprocess.run(["javac", "-d", folder, top/"android/java/org/bloodlang/ui/Glide.java",
                    top/"test/motion/GlideTest.java", top/"android/java/org/bloodlang/ui/SelectionGrip.java",
                    top/"test/motion/SelectionGripTest.java"],check=True)
    subprocess.run(["java", "-ea", "-cp", folder, "org.bloodlang.ui.GlideTest"],check=True)
    subprocess.run(["java", "-ea", "-cp", folder, "org.bloodlang.ui.SelectionGripTest"],check=True)
