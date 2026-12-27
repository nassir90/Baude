package org.bloodlang.ui;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.concurrent.ForkJoinPool;
import java.util.concurrent.RejectedExecutionException;

/** Old transcripts are owned by this batch alone, even if the view closes. */
final class Retired {
    private static native void release(long id);

    static void carry(BloodView.Outbox to, byte[] m) {
        if (m.length != 9 || m[0] != 114) {
            to.take(m);
            return;
        }
        long id = ByteBuffer.wrap(m).order(ByteOrder.LITTLE_ENDIAN).getLong(1);
        if (id == 0) return;
        try {
            ForkJoinPool.commonPool().execute(() -> release(id));
        } catch (RejectedExecutionException stopping) {
            release(id);
        }
    }
}
