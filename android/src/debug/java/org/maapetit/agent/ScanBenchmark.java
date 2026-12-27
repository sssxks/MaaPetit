package org.maapetit.agent;

import android.os.Process;
import android.os.SystemClock;

/** Read-only benchmark. No screenshots are stored and no input events are sent. */
final class ScanBenchmark {
    private static long now() { return SystemClock.elapsedRealtimeNanos(); }

    static String run(TouchGame game, CoastalCore core, CoastalModels models, CoastMask mask,
            int frames, boolean captureOnly, boolean overlap, ScanProfile stages) throws Exception {
        long previous = 0, cpu = 0;
        StringBuilder rows = new StringBuilder();
        try (var source = new ScanFrames(game, core, overlap)) {
            for (int i = -5; i < frames; ++i) {
                var frame = source.next(i + 1 < frames);
                long begin = now();
                frame.core().gearHud(true);
                long hud = now();
                var scan = captureOnly ? null : models.scan(frame.core(), mask, true);
                long shore = scan == null ? hud : scan.segmentedAtNs();
                long fish = scan == null ? 0 : scan.detectNs();
                long end = now();
                long cpuEnd = Process.getElapsedCpuTime();
                if (i >= 0) {
                    if (stages != null) stages.record(frame, scan, null, false, begin, hud, end, end, end, end);
                    var t = frame.timing();
                    rows.append("bench");
                    for (long ns : new long[]{t.checked()-t.start(), t.acquired()-t.checked(),
                            t.scaled()-t.acquired(), t.readable()-t.scaled(), frame.read()-t.readable(),
                            hud-begin, shore-hud, fish, end-previous, end-t.start(),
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
