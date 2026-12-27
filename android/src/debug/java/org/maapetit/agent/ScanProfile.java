package org.maapetit.agent;

import java.io.BufferedWriter;
import java.io.File;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.nio.charset.StandardCharsets;

/** One writer on the decision thread. Keep scalar samples, serialize after the run. */
final class ScanProfile {
    private static final int LIMIT = 16384;
    private static final int HAS_INPUT = 16, MOVING = 32;
    private static final String[] CLOCKS = {
        "start", "checked", "delivered", "acquired", "read", "begin", "hud",
        "view", "submitted", "fish", "shore_start", "prepared", "infer_start", "inferred", "shore",
        "joined", "decision", "dispatch", "finished", "fish_resolved"
    };
    private final long[] times = new long[LIMIT * CLOCKS.length];
    private final byte[] flags = new byte[LIMIT];
    private final long[] sources = new long[LIMIT], sequences = new long[LIMIT];
    private final short[] changed = new short[LIMIT];
    private final int[] previous = new int[24 * 12];
    private long count;

    // Compare the play area, not clocks, UID or touch controls. No pixels
    // leave the sampler. Zero changes is a proxy for a repeated game frame.
    private short compare(int[] pixels) {
        int n = 0, differences = 0;
        for (int y = 112; y < 480; y += 32) {
            for (int x = 180; x < 1120; x += 40) {
                int sample = pixels[y * 1280 + x];
                if (sample != previous[n]) differences++;
                previous[n++] = sample;
            }
        }
        return (short)differences;
    }

    void record(ScanFrames.Frame frame, CoastalModels.Scan scan, NativeRun.Input input, boolean tracking,
            long begin, long hud, long joined, long decision, long dispatch, long finished) {
        int slot = (int)(count++ % LIMIT);
        int i = slot * CLOCKS.length;
        var t = frame.timing();
        sources[slot] = t.imageTimestamp();
        sequences[slot] = t.sequence();
        changed[slot] = compare(frame.core().pixels());
        flags[slot] = (byte)((scan == null ? 1 : 0) | (scan != null && scan.fast() ? 2 : 0)
                | (tracking ? 4 : 0) | (frame.prefetched() ? 8 : 0));
        if (input != null) flags[slot] |= HAS_INPUT | (input.moving() ? MOVING : 0);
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
        times[i++] = finished;
        times[i] = scan == null ? 0 : scan.resolvedNs();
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
                if (n > 0) line.append(",\"changed\":").append(changed[slot]);
                if ((flags[slot] & HAS_INPUT) != 0)
                    line.append(",\"moving\":").append((flags[slot] & MOVING) != 0);
                if (sequences[slot] > 0) {
                    line.append(",\"sequence\":").append(sequences[slot])
                        .append(",\"image_ns\":").append(sources[slot]);
                }
                for (int j = 0; j < CLOCKS.length; j++) {
                    if (j == CLOCKS.length - 1 && times[slot * CLOCKS.length + j] == 0) continue;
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
