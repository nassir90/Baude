package org.bloodlang.ui;

import java.util.ArrayDeque;
import java.util.function.BooleanSupplier;

/** One FIFO per attachment. Only the head can be in preparation. No producer
 * waits for the window and the worker never waits for a parse. */
abstract class WireQueue {
    private static final long MOVING_NS = 400_000, IDLE_NS = 1_000_000;
    private static final int LINE = 2;

    abstract void post(Runnable work);
    abstract void parse(Runnable work);
    abstract long prepare(byte[] data);
    abstract boolean lend(long id);
    abstract void readOlder(long id);
    abstract void discard(long id);
    abstract void deliver(int code, byte[] data, long id);
    abstract boolean moving();
    abstract void request();
    long now() { return System.nanoTime(); }

    private static final class Item {
        final int code;
        final byte[] data;
        final BooleanSupplier current;
        boolean read;
        long id;

        Item(int code, byte[] data, BooleanSupplier current) {
            this.code = code;
            this.data = data;
            this.current = current;
            read = code != LINE || data == null || data.length < 32768;
        }
    }

    private final ArrayDeque<Item> items = new ArrayDeque<>();
    private boolean busy, closed;
    private boolean waiting;

    synchronized boolean offer(int code, byte[] data, BooleanSupplier current) {
        if (closed) return false;
        items.addLast(new Item(code, data, current));
        if (!busy) schedule();
        return true;
    }

    private void schedule() {
        Item head = items.peekFirst();
        busy = head != null;
        if (head == null) return;
        if (head.read) post(this::drain);
        else parse(() -> {
            long id = prepare(head.data);
            if (id == 0) ready(head, id);
            else synchronized (this) {
                if (closed) discard(id);
                else post(() -> {
                    if (head.current.getAsBoolean() && lend(id)) {
                        parse(() -> {
                            readOlder(id);
                            ready(head, id);
                        });
                    } else ready(head, id);
                });
            }
        });
    }

    private synchronized void ready(Item head, long id) {
        if (closed) {
            if (id != 0) discard(id);
            return;
        }
        head.id = id;
        head.read = true;
        post(this::drain);
    }

    // Worker only. A single queued callback stands for the entire burst.
    private void drain() {
        if (moving()) {
            waiting = true;
            request();
        } else slice(IDLE_NS);
    }

    // Rejoin the back of the handler queue so posted input goes first.
    void afterFrame() {
        if (!waiting) return;
        waiting = false;
        post(() -> slice(MOVING_NS));
    }

    private void slice(long budget) {
        long end = now() + budget;
        do {
            Item head;
            synchronized (this) {
                head = items.peekFirst();
                if (head == null || !head.read) break;
                items.removeFirst();
            }
            if (head.current.getAsBoolean()) deliver(head.code, head.data, head.id);
            else if (head.id != 0) discard(head.id);
        } while (now() < end);
        synchronized (this) { schedule(); }
    }

    synchronized void close() {
        closed = true;
        Item head = items.peekFirst();
        if (head != null && head.id != 0) discard(head.id);
        items.clear();
    }
}
