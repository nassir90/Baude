package org.bloodlang.ui;

import java.util.ArrayDeque;
import java.util.ArrayList;

/** Run with javac -d out android/java/org/bloodlang/ui/WireQueue.java test/wire_queue/WireQueueTest.java
 * and java -ea -cp out org.bloodlang.ui.WireQueueTest. */
public final class WireQueueTest extends WireQueue {
    final ArrayDeque<Runnable> worker = new ArrayDeque<>(), reader = new ArrayDeque<>();
    final ArrayList<Integer> seen = new ArrayList<>();
    boolean active = true, current = true;
    long clock;
    int requests, discarded, parsed;

    void post(Runnable r) { worker.add(r); }
    void parse(Runnable r) { reader.add(r); }
    long prepare(byte[] data) { return 73; }
    boolean lend(long id) { return true; }
    void readOlder(long id) { parsed++; }
    void discard(long id) { assert id == 73; discarded++; }
    void deliver(int code, byte[] data, long id) {
        seen.add(id == 0 ? code : (int)id);
        clock += 150_000;
    }
    boolean moving() { return active; }
    void request() { requests++; }
    long now() { return clock; }
    void runWorker() { while (!worker.isEmpty()) worker.remove().run(); }

    public static void main(String[] args) {
        WireQueueTest q = new WireQueueTest();
        for (int i = 0; i < 1000; i++) q.offer(i, null, () -> true);
        assert q.worker.size() == 1;
        q.runWorker();
        assert q.seen.isEmpty() && q.requests == 1;
        q.post(() -> q.seen.add(-1));
        q.afterFrame();
        q.afterFrame();
        q.runWorker();
        assert q.seen.equals(java.util.List.of(-1, 0, 1, 2)) && q.requests == 2;
        q.active = false;
        q.afterFrame();
        q.runWorker();
        assert q.seen.size() == 1001;
        for (int i = 0; i < 1000; i++) assert q.seen.get(i + 1) == i;
        for (int step = 0; step < 5; step++) {
            WireQueueTest a = new WireQueueTest();
            a.offer(2, new byte[65536], () -> a.current);
            a.offer(1, null, () -> true);
            a.runWorker();
            assert a.seen.isEmpty();
            if (step == 0) a.close();
            a.reader.remove().run();
            if (step == 1) a.close();
            a.runWorker();
            if (step == 2) a.close();
            if (!a.reader.isEmpty()) a.reader.remove().run();
            a.runWorker();
            if (step == 3) a.current = false;
            a.afterFrame();
            a.runWorker();
            assert a.discarded == (step < 4 ? 1 : 0);
            if (step < 3) assert a.seen.isEmpty();
            if (step == 3) assert a.seen.equals(java.util.List.of(1));
            if (step == 4) assert a.parsed == 1 && a.seen.equals(java.util.List.of(73, 1));
        }
    }
}
