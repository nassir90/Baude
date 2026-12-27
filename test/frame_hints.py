"""Exercise the actual render-thread policy with unavailable and changing Android services."""
from pathlib import Path
import tempfile, subprocess

source = Path(__file__).resolve().parents[1]/"android/java/org/bloodlang/ui/FrameHints.java"
java = source.read_text().split("final class FrameHints {",1)[1]
with tempfile.TemporaryDirectory() as d:
    path=Path(d)/"Trial.java"
    path.write_text("""
class Trial {
    public static void main(String[] args) {
        FrameHints h = new FrameHints();
        Context c = new Context();
        Process.tid = 2;
        h.start(c, 12000);
        assert h.priority == -10 && h.mainPriority == -10;
        h.refresh(12000); h.report(331);
        assert h.reports==0;
        h.stop();
        assert Process.nice[1]==0 && Process.nice[2]==-4;
        Build.VERSION.SDK_INT=31;
        Process.denied=true;
        h.start(c,12000);
        assert h.priority==-4 && h.mainPriority==0;
        h.stop();
        Process.denied=false;
        c.manager=new PerformanceHintManager();
        h.start(c,12000);
        PerformanceHintManager.Session s=c.manager.session;
        assert s.target==8000;
        h.refresh(12000); h.report(331);
        assert s.last==331 && s.updates==0 && h.reports==1;
        h.refresh(6000);
        assert s.target==4000;
        h.report(557);
        assert s.last==557 && s.updates==1 && s.target==4000 && h.reports==2;
        Process.nice[1]=-12;
        h.stop(); h.stop();
        assert s.closes==1 && Process.nice[2]==-4 && Process.nice[1]==-12;
        h.start(c,10000);
        assert c.manager.session.target==3333 && h.target==3333;
        c.manager.session.fail=true;
        h.report(432);
        h.report(432);
        h.stop();
        assert h.reports==0 && c.manager.session.closes==1 && Process.nice[2]==-4;
        h.start(c,12000);
        assert c.manager.session.target==8000 && h.target==8000;
        h.stop();
        h.start(c,12000);
        assert c.manager.session.target==4000 && h.target==4000;
        h.refresh(6000);
        assert c.manager.session.target==2000 && h.target==2000 && c.manager.session.updates==1;
        h.stop();
    }
}
class Context {
    PerformanceHintManager manager;
    PerformanceHintManager getSystemService(Class<?> type) { return manager; }
}
class Build { static class VERSION { static int SDK_INT=28; } }
class Process {
    static int tid=1;
    static int[] nice={0,0,-4};
    static boolean denied;
    static int myTid(){return tid;}
    static int getThreadPriority(int id){return nice[id];}
    static void setThreadPriority(int id,int value){
        if(denied) throw new SecurityException();
        nice[id]=value;
    }
}
class PerformanceHintManager {
    Session session;
    Session createHintSession(int[] ids,long target){
        assert ids.length==2 && ids[0]==1 && ids[1]==2;
        session=new Session();
        session.target=target;
        return session;
    }
    static class Session {
        long target,last;
        int updates,closes;
        boolean fail;
        void updateTargetWorkDuration(long value){updates++; target=value;}
        void reportActualWorkDuration(long value){
            if(fail) throw new IllegalStateException();
            last=value;
        }
        void close(){closes++;}
    }
}
final class FrameHints {
""" + java)
    subprocess.run(["java","-ea",str(path)],check=True)
