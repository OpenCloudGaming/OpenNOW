package org.webrtc;

import android.media.MediaCodec;
import java.util.concurrent.CountDownLatch;

public final class OpenNowMediaCodecTuning {
    public static volatile CountDownLatch waiting;
    public static void awaitTextureSlot(MediaCodecWrapper codec, Object lock, MediaCodec.BufferInfo info) {
        if (codec == null || info == null || !Thread.holdsLock(lock)) throw new AssertionError();
        CountDownLatch latch = waiting;
        if (latch == null) return;
        latch.countDown();
        try {
            // A long test-only timeout lets a deterministic second worker signal us.
            lock.wait(10000);
        } catch (InterruptedException error) {
            throw new AssertionError(error);
        }
    }

    public static boolean dropSupersededTexture(MediaCodecWrapper codec, int index, MediaCodec.BufferInfo info) {
        return codec != null && index == 7 && info != null;
    }
}
