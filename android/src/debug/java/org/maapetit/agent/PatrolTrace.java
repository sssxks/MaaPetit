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
    private static final int INTERVAL_MS = 250, SLOTS = 8, LIMIT = 2 * 1024 * 1024;
    private final File directory;
    private final long started = System.currentTimeMillis();
    private final long scanInterval;
    private Ring active = new Ring(), spare = new Ring();
    private Thread writer;
    private NativeRun.Request phase;
    private String outcome = "interrupted";

    void finished(String status) { outcome = status; }
    private long next, released, count, copyNs, peakNs, writeNs, cpuNs, bytes, skipped, saved, failed;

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

    private static final class Ring {
        final Frame[] frames = new Frame[FRAMES];
        int cursor, size;
        // Keep inter-frame corrections even after a long wait has displaced
        // their screenshots. Never grow the history on an endless patrol.
        final java.util.ArrayDeque<String> aim = new java.util.ArrayDeque<>(64);

        void record(String step) {
            if (aim.size() == 64) aim.removeFirst();
            aim.addLast(step);
        }

        Ring() { Arrays.setAll(frames, i -> new Frame()); }

        Frame take() {
            Frame frame = frames[cursor];
            cursor = (cursor + 1) % FRAMES;
            if (size < FRAMES) size++;
            return frame;
        }

        void encode(ZipOutputStream zip) throws IOException {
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
                if (!aim.isEmpty()) {
                    zip.putNextEntry(new ZipEntry("aim.txt"));
                    for (String step : aim) zip.write((step + "\n").getBytes(StandardCharsets.UTF_8));
                }
            } finally {
                image.recycle();
            }
        }
    }

    void sample(long ms, NativeRun.Request request, NativeRun.Input input, int flags, NativeRun task,
                int[] pixels, byte[] mask, String detections, long held, long age) {
        if (request == NativeRun.Request.AIM) {
            if (input == NativeRun.Input.AIM) active.aim.clear();
            active.record(ms + " " + request + " " + input + " flags=" + flags + task.motion(input)
                    + " heldMs=" + held + " ageMs=" + age + detections);
        }
        // Preserve the actual corrections and the bobber just after release.
        // Decimate the long wait so it cannot displace a normal cast.
        if (phase == request && ms < next && input != NativeRun.Input.STOP
                && input != NativeRun.Input.SWIPE && input != NativeRun.Input.RELEASE
                && input != NativeRun.Input.ADJUST) return;
        long start = SystemClock.elapsedRealtimeNanos();
        phase = request;
        if (request == NativeRun.Request.AIM && input == NativeRun.Input.RELEASE) released = ms;
        next = ms + switch (request) {
            case AIM -> 100;
            case BITE -> ms - released < 600 ? 150 : 4000;
            case SCAN -> scanInterval;
            default -> INTERVAL_MS;
        };
        active.take().set(pixels, mask, ms + " " + request + " " + input + " flags=" + flags
                + task.motion(input) + detections);
        long elapsed = SystemClock.elapsedRealtimeNanos() - start;
        peakNs = Math.max(peakNs, elapsed);
        copyNs += elapsed;
        count++;
    }

    /** Hand over one complete ring. A busy writer can only drop a diagnostic. */
    void landing(int sample, String name, CatchSheet sheet) {
        if (name == null || sample == 1 || sample % 20 == 0) {
            save(name == null ? "unconfirmed" : "caught " + name, sheet);
        }
    }

    void missed(NativeRun.Request nextPhase) {
        if (nextPhase == NativeRun.Request.SCAN || nextPhase == NativeRun.Request.DONE) {
            save("missed", null);
        }
    }

    private void save(String reason, CatchSheet sheet) {
        if (writer != null && writer.isAlive()) {
            skipped++;
            return;
        }
        var toast = sheet != null ? sheet.snapshot() : null;
        var full = active;
        active = spare;
        active.cursor = active.size = 0;
        active.aim.clear();
        spare = full;
        writer = new Thread(() -> {
            Process.setThreadPriority(Process.THREAD_PRIORITY_BACKGROUND);
            try {
                store(full, toast, reason, false);
            } finally {
                if (toast != null) toast.recycle();
            }
        }, "CoastalTrace");
        writer.start();
    }

    private File oldest() {
        File oldest = null;
        for (int i = 0; i < SLOTS; i++) {
            var file = new File(directory, "event-" + i + ".zip");
            if (!file.exists()) return file;
            if (oldest == null || file.lastModified() < oldest.lastModified()) oldest = file;
        }
        return oldest;
    }

    /** Eight events, one last stop, one temporary file. Enforce the bound before writing. */
    private void store(Ring ring, Bitmap toast, String reason, boolean terminal) {
        long start = SystemClock.elapsedRealtimeNanos(), cpu = Debug.threadCpuTimeNanos();
        File temp = new File(directory, "pending.zip");
        try {
            Files.createDirectories(directory.toPath());
            File target = terminal ? new File(directory, "end.zip") : oldest();
            try (var stream = new FileOutputStream(temp);
                 var zip = new ZipOutputStream(new BufferedOutputStream(new Limited(stream)))) {
                zip.setLevel(1);
                ring.encode(zip);
                zip.putNextEntry(new ZipEntry("started.txt"));
                zip.write(Long.toString(started).getBytes(StandardCharsets.UTF_8));
                zip.putNextEntry(new ZipEntry("outcome.txt"));
                zip.write(reason.getBytes(StandardCharsets.UTF_8));
                if (toast != null) {
                    zip.putNextEntry(new ZipEntry("toast.png"));
                    if (!toast.compress(Bitmap.CompressFormat.PNG, 100, zip)) throw new IOException("Trace PNG");
                }
            }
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

    private static final class Limited extends OutputStream {
        final OutputStream stream;
        int remaining = LIMIT;
        Limited(OutputStream stream) { this.stream = stream; }
        @Override public void write(int b) throws IOException {
            if (remaining == 0) throw new IOException("Trace too large");
            remaining--;
            stream.write(b);
        }
        @Override public void write(byte[] data, int off, int length) throws IOException {
            if (length > remaining) throw new IOException("Trace too large");
            remaining -= length;
            stream.write(data, off, length);
        }
    }

    String stats() {
        return "traceSamples=" + count + " started=" + started + " copyUs=" + copyNs / 1000 + " peakUs=" + peakNs / 1000
                + " saved=" + saved + " skipped=" + skipped + " failed=" + failed + " bytes=" + bytes
                + " writeMs=" + writeNs / 1_000_000 + " cpuMs=" + cpuNs / 1_000_000;
    }

    @Override public void close() throws InterruptedException {
        if (writer != null) writer.join();
        if (active.size > 0) store(active, null, outcome, true);
    }
}
