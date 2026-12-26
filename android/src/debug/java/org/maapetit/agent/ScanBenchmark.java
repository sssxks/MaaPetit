package org.maapetit.agent;

import android.graphics.Bitmap;
import android.os.Process;
import android.os.SystemClock;
import android.os.Trace;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

/** Read-only benchmark. No screenshots are stored and no input events are sent. */
final class ScanBenchmark {
    private record Frame(CoastalCore core, TouchGame.Capture timing, long read) {}

    private static long now() { return SystemClock.elapsedRealtimeNanos(); }

    private static Frame capture(TouchGame game, CoastalCore core) {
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

    static String run(TouchGame game, CoastalCore core, CoastalModels models, CoastMask mask,
            int frames, boolean captureOnly, boolean overlap) throws Exception {
        var worker = overlap ? Executors.newSingleThreadExecutor() : null;
        var buffers = new CoastalCore[]{core, overlap ? new CoastalCore() : core};
        Future<Frame> pending = null;
        long previous = 0, cpu = 0;
        StringBuilder rows = new StringBuilder();
        try {
            for (int i = -5; i < frames; ++i) {
                // Exactly one capture in flight. The other buffer belongs to inference.
                Frame frame = pending == null ? capture(game, buffers[i & 1]) : pending.get();
                if (worker != null && i + 1 < frames) {
                    var next = buffers[(i + 1) & 1];
                    pending = worker.submit(() -> capture(game, next));
                }
                long begin = now();
                frame.core.hud();
                long hud = now();
                Trace.beginSection("MaaPetit.scan");
                long shore;
                try {
                    shore = captureOnly ? hud : models.scan(frame.core, mask).segmentedAtNs();
                } finally {
                    Trace.endSection();
                }
                long end = now();
                long cpuEnd = Process.getElapsedCpuTime();
                if (i >= 0) {
                    var t = frame.timing;
                    rows.append("bench");
                    for (long ns : new long[]{t.checked()-t.start(), t.acquired()-t.checked(),
                            t.scaled()-t.acquired(), t.readable()-t.scaled(), frame.read-t.readable(),
                            hud-begin, shore-hud, end-shore, end-previous, end-t.start(),
                            end-t.acquired(), begin-frame.read}) {
                        rows.append(' ').append(ns / 1000);
                    }
                    rows.append(' ').append(cpuEnd-cpu).append('\n');
                }
                previous = end;
                cpu = cpuEnd;
            }
            return rows.toString();
        } finally {
            if (worker != null) {
                worker.shutdownNow();
                if (!worker.awaitTermination(3, TimeUnit.SECONDS))
                    throw new IllegalStateException("Capture thread failed to stop");
            }
        }
    }
}
