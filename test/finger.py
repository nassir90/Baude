"""Run BloodView's real move branch with a fake finger, without a display or Android runtime."""
import pathlib, subprocess, tempfile

top = pathlib.Path(__file__).resolve().parents[1]
src = (top / "android/java/org/bloodlang/ui/BloodView.java").read_text()
move = src.split("} else if (action == MotionEvent.ACTION_MOVE) {")[-1].split("} else if (action == MotionEvent.ACTION_UP)")[0]
dp = next(line for line in src.splitlines() if "private int dp(float" in line)
test = """
class Finger {
    static final int MOVE=3, BLUR=4, SCROLL=6, CHANGED=0, BEGAN=1, PRECISE=0;
    float density=3.15f, x, y, fromX, fromY, fingerX, fingerY;
    int ns, totalX, totalY, calls;
    boolean dragging, scrolling, scrubbing, interruptedGlide;
    Finger config=this, e=this, scroll=this;
    void move(long time,float dy,float dx){
        assert dy==fingerY-fromY && dx==fingerX-fromX;
    }
    float getX(){return fingerX;}
    float getY(){return fingerY;}
    int getScaledTouchSlop(){return 21;}
    void send(int kind,int mods,int a,int b,long t,Object data){
        if(kind!=SCROLL)throw new AssertionError();
        calls++; totalX+=a; totalY+=b;
    }
    DP
    void move(float a,float b){
        fingerX=a; fingerY=b;
        BRANCH
    }
    public static void main(String[] args) {
        for(int dir:new int[]{1,-1}){
            Finger f=new Finger();
            f.move(0,21*dir);
            assert f.calls==0;
            f.move(0,24*dir);
            assert f.totalY==f.dp(3*dir):"first travel "+f.totalY+" expected "+f.dp(3*dir);
            for(int i=1;i<=200;i++) f.move(0,(24+i)*dir);
            assert f.totalY==f.dp(203*dir):"subpixels lost";
            f.move(0,21*dir);
            assert f.totalY==0;
        }
        Finger f=new Finger();
        f.interruptedGlide = true;
        f.move(0,4);
        assert f.totalY==f.dp(4):"second flick lost its first move";
        f=new Finger();
        f.move(18,24);
        assert f.totalX==f.dp(5.4f) && f.totalY==f.dp(7.2f);
    }
}
""".replace("DP",dp).replace("BRANCH",move)
with tempfile.TemporaryDirectory() as folder:
    path = pathlib.Path(folder)/"Finger.java"
    path.write_text(test)
    subprocess.run(["java", "-ea", str(path)],check=True)

# The same physical speed and density as the external motion probe.
with tempfile.TemporaryDirectory() as folder:
    subprocess.run(["javac", "-d", folder, top/"android/java/org/bloodlang/ui/Glide.java",
                    top/"test/motion/GlideTest.java"],check=True)
    subprocess.run(["java", "-ea", "-cp", folder, "org.bloodlang.ui.GlideTest"],check=True)
