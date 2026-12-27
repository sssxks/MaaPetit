package org.maapetit.agent;

import android.graphics.Bitmap;
import android.os.Debug;
import android.os.Process;
import android.os.SystemClock;
import android.util.Log;
import java.io.BufferedOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.Arrays;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/** Opt-in local field diagnostics. No extra screenshots, no frame queue. */
final class PatrolTrace implements AutoCloseable {
    private static final int WIDTH = 320, HEIGHT = 144, FRAMES = 24;
    private static final int INTERVAL_MS = 250, LIMIT = 2 * 1024 * 1024;
    // Frequent control shots must not evict a rare missed cast.
    private enum Kind {
        CONTROL(0, 2), MISS(2, 6), OTHER(6, 8);
        final int start, end;
        Kind(int start, int end) { this.start = start; this.end = end; }
    }
    private final File directory;
    private final long started = System.currentTimeMillis();
    private final long scanInterval;
    private Ring active = new Ring(), spare = new Ring();
    private Thread writer;
    private NativeRun.Request phase;
    private String outcome = "interrupted";

    void finished(String status) { outcome = status; }
    private long next, released, count, copyNs, peakNs, writeNs, cpuNs, bytes, skipped, saved, failed;
    private long nextMissingDip;

    PatrolTrace(File cache, int surveySeconds) {
        directory = new File(cache, "coastal-trace");
        // With no casts, use the same terminal ring to show the route,
        // reserving one frame for the stop and one for an unexpected turn.
        scanInterval = Math.max(INTERVAL_MS, surveySeconds * 1000L / (FRAMES - 2));
    }

    private static final class Frame {
        final int[] pixels = new int[WIDTH * HEIGHT];
        final byte[] mask = new byte[320 * 192];
        boolean shore;
        String details;

        void set(int[] image, byte[] labels, String text) {
            details = text;
            shore = labels != null;
            if (shore) System.arraycopy(labels, 0, mask, 0, mask.length);
            // Sample the already normalized game frame. Omit the UID.
            for (int y = 0; y < HEIGHT; y++) {
                int row = (y * 4 + 2) * 1280 + 2;
                for (int x = 0; x < WIDTH; x++) pixels[y * WIDTH + x] = image[row + x * 4];
                if (y >= HEIGHT - 6) Arrays.fill(pixels, y * WIDTH + WIDTH - 60, (y + 1) * WIDTH, 0xff000000);
            }
        }
    }

    /** Lossless pixels from the 1280×576 source, before detector resizing.
     * Only allocate on the first relevant frame, never during a survey. */
    private static final class Detail {
        private final int width, height;
        private int[] pixels;
        long time = -1;

        Detail(int width, int height) {
            this.width = width;
            this.height = height;
        }

        void set(long ms, int[] frame, int left, int top) {
            if (pixels == null) pixels = new int[width * height];
            for (int y = 0; y < height; y++) {
                System.arraycopy(frame, (top + y) * 1280 + left, pixels, y * width, width);
                if (top + y >= 552 && left + width > 1040)
                    Arrays.fill(pixels, y * width + Math.max(0, 1040 - left), (y + 1) * width, 0xff000000);
            }
            time = ms;
        }

        void encode(ZipOutputStream zip, String stage) throws IOException {
            encode(zip, stage + "-" + time + ".png", 0, width, height);
        }

        void encode(ZipOutputStream zip, String name, int offset, int w, int h) throws IOException {
            if (time < 0) return;
            Bitmap image = Bitmap.createBitmap(pixels, offset, width, w, h, Bitmap.Config.ARGB_8888);
            try {
                zip.putNextEntry(new ZipEntry(name));
                if (!image.compress(Bitmap.CompressFormat.PNG, 100, zip)) throw new IOException("Aim crop");
            } finally {
                image.recycle();
            }
        }
    }

    private static final class Ring {
        final Detail opening = new Detail(384, 448), release = new Detail(1280, 576);
        // Splash, acquisition, then sparse samples past the first few knocks.
        static final int[] WATER_MS = {700, 1700, 1930, 2160, 2390, 3400, 6600, 9600};
        final Detail[] water = new Detail[WATER_MS.length];
        final Detail hook = new Detail(80, 80), dip = new Detail(160, 160);
        int firstDip;
        final int[] cue = new int[7];
        final int[] anchor = new int[2];
        int nextWater, left, top;
        boolean sawReticle, slow, obscured;
        long pressed;
        final Frame[] frames = new Frame[FRAMES];
        int cursor, size;
        // Keep inter-frame corrections even after a long wait has displaced
        // their screenshots. Never grow the history on an endless patrol.
        final java.util.ArrayDeque<String> aim = new java.util.ArrayDeque<>(64);

        void resetAim(long ms) {
            aim.clear();
            opening.time = release.time = hook.time = dip.time = -1;
            cue[1] = 0;
            nextWater = water.length;
            for (Detail patch : water) patch.time = -1;
            sawReticle = slow = obscured = false;
            pressed = ms;
        }

        void record(String step) {
            if (aim.size() == 64) aim.removeFirst();
            aim.addLast(step);
        }

        Ring() {
            Arrays.setAll(frames, i -> new Frame());
            Arrays.setAll(water, i -> new Detail(160, 160));
            nextWater = water.length;
        }

        Frame take() {
            Frame frame = frames[cursor];
            cursor = (cursor + 1) % FRAMES;
            if (size < FRAMES) size++;
            return frame;
        }

        void encode(ZipOutputStream zip, boolean details, boolean full) throws IOException {
            Bitmap image = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888);
            StringBuilder index = new StringBuilder();
            try {
                for (int i = 0; i < size; i++) {
                    Frame frame = frames[(cursor + FRAMES - size + i) % FRAMES];
                    image.setPixels(frame.pixels, 0, WIDTH, 0, 0, WIDTH, HEIGHT);
                    index.append(i).append(' ').append(frame.details).append('\n');
                    zip.putNextEntry(new ZipEntry(i + ".jpg"));
                    if (!image.compress(Bitmap.CompressFormat.JPEG, 86, zip)) throw new IOException("Trace JPEG");
                    if (frame.shore) {
                        zip.putNextEntry(new ZipEntry(i + ".mask"));
                        zip.write(frame.mask);
                    }
                }
                zip.putNextEntry(new ZipEntry("frames.txt"));
                zip.write(index.toString().getBytes(StandardCharsets.UTF_8));
                if (details) opening.encode(zip, "opening");
                if (full)
                    release.encode(zip, "aim-" + release.time + ".frame.png", 0, 1280, 576);
                else if (details)
                    release.encode(zip, "release-" + release.time + ".png", 80 * 1280 + 448, 384, 448);
                if (hook.time >= 0) {
                    hook.encode(zip, "hook-" + cue[2] + "-" + cue[3] + "-" + cue[4]
                            + "-" + cue[5] + "-" + cue[6]);
                }
                if (dip.time >= 0) dip.encode(zip, "dip-" + left + "-" + top + "-" + firstDip);
                for (Detail patch : water) {
                    if (patch.time >= 0) patch.encode(zip, "water-" + left + "-" + top);
                }
                if (!aim.isEmpty()) {
                    zip.putNextEntry(new ZipEntry("aim.txt"));
                    for (String step : aim) zip.write((step + "\n").getBytes(StandardCharsets.UTF_8));
                }
            } finally {
                image.recycle();
            }
        }
    }

    void sample(long ms, NativeRun.Request request, NativeRun.Input input, int flags, String motion,
                int[] pixels, byte[] mask, String detections, long held, long age, int proposals) {
        long start = SystemClock.elapsedRealtimeNanos();
        if (request == NativeRun.Request.AIM) {
            if (input == NativeRun.Input.AIM) active.resetAim(ms);
            active.record(ms + " " + request + " " + input + " flags=" + flags + motion
                    + " heldMs=" + held + " ageMs=" + age + " proposals=" + proposals + detections);
            active.sawReticle |= (flags & CoastalCore.RETICLE) != 0;
            if (!active.sawReticle && held - age >= 280 && input != NativeRun.Input.RELEASE) {
                active.opening.set(ms, pixels, 448, 80);
                active.slow |= held - age >= 500;
            }
            if (input == NativeRun.Input.RELEASE) {
                active.obscured = (flags & (CoastalCore.HIT | CoastalCore.FISH)) == CoastalCore.HIT;
                active.slow |= ms - active.pressed >= 1250;
            }
        }
        // Preserve the actual corrections and the bobber just after release.
        // Decimate the long wait so it cannot displace a normal cast.
        if (phase == request && ms < next && input != NativeRun.Input.STOP
                && input != NativeRun.Input.SWIPE && input != NativeRun.Input.RELEASE
                && input != NativeRun.Input.ADJUST) {
            if (request == NativeRun.Request.AIM) measure(start);
            return;
        }
        phase = request;
        if (request == NativeRun.Request.AIM && input == NativeRun.Input.RELEASE) released = ms;
        next = ms + switch (request) {
            case AIM -> 100;
            case BITE -> ms - released < 600 ? 150 : 4000;
            case SCAN -> scanInterval;
            default -> INTERVAL_MS;
        };
        active.take().set(pixels, mask, ms + " " + request + " " + input + " flags=" + flags
                + motion + detections);
        count++;
        measure(start);
    }

    private void measure(long start) {
        long elapsed = SystemClock.elapsedRealtimeNanos() - start;
        peakNs = Math.max(peakNs, elapsed);
        copyNs += elapsed;
    }

    void landing(int sample, String name, CatchSheet sheet) {
        if (name == null || sample == 1 || sample % 20 == 0) {
            save(name == null ? Kind.OTHER : Kind.CONTROL, name == null ? "unconfirmed" : "caught " + name, sheet);
        }
    }

    void released(NativeRun task, int[] pixels) {
        // Copy after touch-up, before the next observation reuses this frame.
        long start = SystemClock.elapsedRealtimeNanos();
        active.release.set(released, pixels, 0, 0);
        measure(start);
        if (task.bobberAnchor(active.anchor)) {
            active.left = Math.max(0, Math.min(1280 - 160, active.anchor[0] - 80));
            active.top = Math.max(0, Math.min(576 - 160, active.anchor[1] - 80));
            active.nextWater = 0;
        }
    }

    void bite(long waitMs, int[] pixels, int[] sample, boolean hooked) {
        // The native HUD pass scores the hook. Copy only improvements,
        // with one crop including the game background around the cue.
        if (sample[1] > active.cue[1]) {
            long start = SystemClock.elapsedRealtimeNanos();
            System.arraycopy(sample, 0, active.cue, 0, active.cue.length);
            int left = Math.max(0, Math.min(1280 - 80, sample[2] + sample[4] / 2 - 40));
            int top = Math.max(0, Math.min(576 - 80, sample[3] + sample[4] / 2 - 40));
            active.hook.set(waitMs, pixels, left, top);
            measure(start);
        }
        // Rust reports the original onset once a second observation
        // confirms the dip. Keep that confirmation and both timestamps.
        if (sample[0] > 0 && active.dip.time < 0) {
            long start = SystemClock.elapsedRealtimeNanos();
            active.firstDip = sample[0];
            active.dip.set(waitMs, pixels, active.left, active.top);
            measure(start);
        }
        if (hooked) return;
        while (active.nextWater < active.water.length) {
            int due = Ring.WATER_MS[active.nextWater];
            if (waitMs < due) return;
            int index = active.nextWater++;
            if (waitMs - due > 210) continue;
            long start = SystemClock.elapsedRealtimeNanos();
            active.water[index].set(waitMs, pixels, active.left, active.top);
            measure(start);
            return;
        }
    }

    void afterBite(NativeRun.Request nextPhase, boolean missingDip) {
        if (nextPhase == NativeRun.Request.SCAN || nextPhase == NativeRun.Request.DONE) {
            save(Kind.MISS, "missed", null);
        } else if (active.obscured) {
            save(Kind.OTHER, "obscured hit", null);
        } else if (active.slow) {
            // Archive before a long fight can overwrite the opening.
            save(Kind.OTHER, "slow aim", null);
        } else if (missingDip && active.water[1].time >= 0 && released >= nextMissingDip) {
            // Lighting can invalidate the detector for many casts in a row.
            // Keep at most one such example per minute, without delaying misses.
            nextMissingDip = released + 60_000;
            save(Kind.OTHER, "missing dip", null);
        }
    }

    /** Hand over one complete ring. A busy writer can only drop a diagnostic. */
    private void save(Kind kind, String reason, CatchSheet sheet) {
        if (writer != null && writer.isAlive()) {
            skipped++;
            return;
        }
        var toast = sheet != null ? sheet.snapshot() : null;
        var full = active;
        active = spare;
        active.cursor = active.size = 0;
        active.resetAim(0);
        spare = full;
        writer = new Thread(() -> {
            Process.setThreadPriority(Process.THREAD_PRIORITY_BACKGROUND);
            try {
                store(full, toast, reason, kind);
            } finally {
                if (toast != null) toast.recycle();
            }
        }, "CoastalTrace");
        writer.start();
    }

    private File oldest(Kind kind) {
        File oldest = null;
        for (int i = kind.start; i < kind.end; i++) {
            var file = new File(directory, "event-" + i + ".zip");
            if (!file.exists()) return file;
            if (oldest == null || file.lastModified() < oldest.lastModified()) oldest = file;
        }
        return oldest;
    }

    /** Eight events, one last stop, one temporary file. Enforce the bound before writing. */
    private void store(Ring ring, Bitmap toast, String reason, Kind kind) {
        long start = SystemClock.elapsedRealtimeNanos(), cpu = Debug.threadCpuTimeNanos();
        File temp = new File(directory, "pending.zip");
        try {
            Files.createDirectories(directory.toPath());
            File target = kind == null ? new File(directory, "end.zip") : oldest(kind);
            // A noisy full frame must not displace the original incident.
            if (!write(temp, ring, toast, reason, true)
                    && (ring.release.time < 0 || !write(temp, ring, toast, reason, false)))
                throw new IOException("Trace too large");
            Files.move(temp.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE,
                    StandardCopyOption.REPLACE_EXISTING);
            saved++;
            bytes += target.length();
        } catch (IOException | RuntimeException error) {
            failed++;
            Log.w("MaaPetit", "Could not save local trace", error);
        } finally {
            writeNs += SystemClock.elapsedRealtimeNanos() - start;
            cpuNs += Debug.threadCpuTimeNanos() - cpu;
        }
    }

    private boolean write(File file, Ring ring, Bitmap toast, String reason, boolean full) throws IOException {
        try (var stream = new FileOutputStream(file)) {
            var limit = new Limited(stream);
            try (var zip = new ZipOutputStream(new BufferedOutputStream(limit))) {
                zip.setLevel(1);
                ring.encode(zip, toast == null, full);
                zip.putNextEntry(new ZipEntry("started.txt"));
                zip.write(Long.toString(started).getBytes(StandardCharsets.UTF_8));
                zip.putNextEntry(new ZipEntry("outcome.txt"));
                zip.write(reason.getBytes(StandardCharsets.UTF_8));
                if (toast != null) {
                    zip.putNextEntry(new ZipEntry("toast.png"));
                    if (!toast.compress(Bitmap.CompressFormat.PNG, 100, zip)) throw new IOException("Trace PNG");
                }
            }
            return limit.remaining >= 0;
        }
    }

    private static final class Limited extends OutputStream {
        final OutputStream stream;
        int remaining = LIMIT;
        Limited(OutputStream stream) { this.stream = stream; }
        // Bitmap.compress consumes stream exceptions. Discard excess bytes
        // and check after closing the ZIP, including its directory.
        private boolean fits(int length) {
            remaining = length > remaining ? -1 : remaining - length;
            return remaining >= 0;
        }
        @Override public void write(int b) throws IOException {
            if (fits(1)) stream.write(b);
        }
        @Override public void write(byte[] data, int off, int length) throws IOException {
            if (fits(length)) stream.write(data, off, length);
        }
    }

    String stats() {
        return "traceSamples=" + count + " started=" + started + " copyUs=" + copyNs / 1000 + " peakUs=" + peakNs / 1000
                + " saved=" + saved + " skipped=" + skipped + " failed=" + failed + " bytes=" + bytes
                + " writeMs=" + writeNs / 1_000_000 + " cpuMs=" + cpuNs / 1_000_000;
    }

    @Override public void close() throws InterruptedException {
        if (writer != null) writer.join();
        if (active.size > 0) store(active, null, outcome, null);
    }
}
