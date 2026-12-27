package org.maapetit.agent;

import java.io.BufferedWriter;
import java.io.File;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.nio.charset.StandardCharsets;

/** One writer on the decision thread. Keep timestamps only, serialize after the run. */
final class ScanProfile {
    private static final int LIMIT = 16384;
    private static final String[] CLOCKS = {
        "start", "checked", "delivered", "acquired", "read", "begin", "hud",
        "view", "submitted", "fish", "shore_start", "prepared", "infer_start", "inferred", "shore",
        "joined", "decision", "dispatch", "finished"
    };
    private final long[] times = new long[LIMIT * CLOCKS.length];
    private final byte[] flags = new byte[LIMIT];
    private long count;

    void record(ScanFrames.Frame frame, CoastalModels.Scan scan, boolean tracking,
            long begin, long hud, long joined, long decision, long dispatch, long finished) {
        int slot = (int)(count++ % LIMIT);
        int i = slot * CLOCKS.length;
        var t = frame.timing();
        flags[slot] = (byte)((scan == null ? 1 : 0) | (scan != null && scan.fast() ? 2 : 0)
                | (tracking ? 4 : 0) | (frame.prefetched() ? 8 : 0));
        times[i++] = t.start();
        times[i++] = t.checked();
        times[i++] = t.delivered();
        times[i++] = t.acquired();
        times[i++] = frame.read();
        times[i++] = begin;
        times[i++] = hud;
        // HUD-only frames do not execute either branch. Collapse both to zero duration.
        times[i++] = scan == null ? hud : scan.viewAtNs();
        times[i++] = scan == null ? hud : scan.submittedAtNs();
        times[i++] = scan == null ? hud : scan.submittedAtNs() + scan.detectNs();
        times[i++] = scan == null ? hud : scan.shore().startedNs();
        times[i++] = scan == null ? hud : scan.shore().preparedNs();
        times[i++] = scan == null ? hud : scan.shore().inferenceStartNs();
        times[i++] = scan == null ? hud : scan.shore().inferredNs();
        times[i++] = scan == null ? hud : scan.segmentedAtNs();
        times[i++] = joined;
        times[i++] = decision;
        times[i++] = dispatch;
        times[i] = finished;
    }

    String save(File cache) throws IOException {
        var path = new File(cache, "coastal-scans.jsonl");
        var file = new android.util.AtomicFile(path);
        var stream = file.startWrite();
        try {
            var out = new BufferedWriter(new OutputStreamWriter(stream, StandardCharsets.UTF_8));
            var line = new StringBuilder(512);
            for (long n = Math.max(0, count - LIMIT); n < count; n++) {
                int slot = (int)(n % LIMIT);
                line.setLength(0);
                line.append("{\"scan\":").append(n)
                    .append(",\"hud_only\":").append((flags[slot] & 1) != 0)
                    .append(",\"fast\":").append((flags[slot] & 2) != 0)
                    .append(",\"tracking\":").append((flags[slot] & 4) != 0)
                    .append(",\"prefetched\":").append((flags[slot] & 8) != 0);
                for (int j = 0; j < CLOCKS.length; j++) {
                    line.append(",\"").append(CLOCKS[j]).append("\":")
                        .append(times[slot * CLOCKS.length + j] / 1000);
                }
                out.write(line.append("}\n").toString());
            }
            out.flush();
            file.finishWrite(stream);
        } catch (IOException | RuntimeException error) {
            file.failWrite(stream);
            throw error;
        }
        return "scans=" + count + " retained=" + Math.min(count, LIMIT) + " cache/" + path.getName();
    }
}
