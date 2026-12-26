package org.maapetit.agent;

import android.graphics.Bitmap;
import android.os.SystemClock;
import android.os.Trace;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

/** A single consumer owns the returned pixels until it requests another scan. */
final class ScanFrames implements AutoCloseable {
    private final TouchGame game;
    private final CoastalCore first, second;
    private final ExecutorService worker;
    private Future<Frame> pending;

    ScanFrames(TouchGame game, CoastalCore core, boolean overlap) {
        this.game = game;
        first = core;
        second = overlap ? new CoastalCore() : null;
        worker = overlap ? Executors.newSingleThreadExecutor() : null;
    }

    record Frame(CoastalCore core, TouchGame.Capture timing, long read) {}

    private static long now() { return SystemClock.elapsedRealtimeNanos(); }

    private Frame capture(CoastalCore core) {
        Trace.beginSection("MaaPetit.capture");
        try {
            Bitmap bitmap = game.frame();
            try {
                core.read(bitmap);
                return new Frame(core, game.timing(), now());
            } finally {
                bitmap.recycle();
            }
        } finally {
            Trace.endSection();
        }
    }

    Frame next(boolean prefetch) throws InterruptedException {
        Frame frame = pending == null ? capture(first) : receive();
        if (prefetch && worker != null) {
            var other = frame.core() == first ? second : first;
            pending = worker.submit(() -> capture(other));
        }
        return frame;
    }

    /** Join before reusing either buffer or taking a post-gesture screenshot. */
    void discard() throws InterruptedException {
        if (pending != null) receive();
    }

    private Frame receive() throws InterruptedException {
        try {
            return pending.get();
        } catch (ExecutionException error) {
            // Preserve LostFocus so interruption still reports catches already landed.
            if (error.getCause() instanceof RuntimeException cause) throw cause;
            if (error.getCause() instanceof Error cause) throw cause;
            throw new IllegalStateException("Capture failed", error.getCause());
        } finally {
            pending = null;
        }
    }

    @Override public void close() throws InterruptedException {
        if (worker != null) {
            worker.shutdownNow();
            if (!worker.awaitTermination(3, TimeUnit.SECONDS))
                throw new IllegalStateException("Capture thread failed to stop");
        }
    }
}
