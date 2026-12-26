package org.maapetit.agent;

import android.os.Process;
import android.os.SystemClock;

/** Read-only benchmark. No screenshots are stored and no input events are sent. */
final class ScanBenchmark {
    private static long now() { return SystemClock.elapsedRealtimeNanos(); }

    static String run(TouchGame game, CoastalCore core, CoastalModels models, CoastMask mask,
            int frames, boolean captureOnly, boolean overlap) throws Exception {
        long previous = 0, cpu = 0;
        StringBuilder rows = new StringBuilder();
        try (var source = new ScanFrames(game, core, overlap)) {
            for (int i = -5; i < frames; ++i) {
                var frame = source.next(i + 1 < frames);
                long begin = now();
                frame.core().hud();
                long hud = now();
                long shore = captureOnly ? hud : models.scan(frame.core(), mask).segmentedAtNs();
                long end = now();
                long cpuEnd = Process.getElapsedCpuTime();
                if (i >= 0) {
                    var t = frame.timing();
                    rows.append("bench");
                    for (long ns : new long[]{t.checked()-t.start(), t.acquired()-t.checked(),
                            t.scaled()-t.acquired(), t.readable()-t.scaled(), frame.read()-t.readable(),
                            hud-begin, shore-hud, end-shore, end-previous, end-t.start(),
                            end-t.delivered(), begin-frame.read()}) {
                        rows.append(' ').append(ns / 1000);
                    }
                    rows.append(' ').append(cpuEnd-cpu).append('\n');
                }
                previous = end;
                cpu = cpuEnd;
            }
            return rows.toString();
        }
    }
}
