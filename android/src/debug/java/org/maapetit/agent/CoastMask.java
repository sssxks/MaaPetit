package org.maapetit.agent;

import android.content.Context;
import android.os.SystemClock;
import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.nio.IntBuffer;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Low-resolution coastal classes in desktop viewport coordinates. */
final class CoastMask implements AutoCloseable {
    private static final int WIDTH = 320, HEIGHT = 192, AREA = WIDTH * HEIGHT;
    private static final long[] SHAPE = {1, 3, HEIGHT, WIDTH};

    interface Agent extends Library {
        int maapetit_coast_input_v1(IntBuffer view, int bytes, Pointer input, int capacity);
        int maapetit_coast_mask_v1(Pointer logits, int count, byte[] mask, int capacity);
    }
    private static final Agent API = Native.load("petit_agent", Agent.class);

    private final FloatBuffer input, logits;
    private final NativeModel compiled;
    private final OnnxModel session;
    private final ExecutorService worker;
    private boolean closed;

    String finishProfile() throws IOException {
        return compiled != null ? compiled.finishProfile() : session.endProfiling();
    }

    private final ScanOptions.Shore provider;

    String configuration() { return "shore=" + (compiled != null ? "PETIT_INT8_" + provider : provider) + " parallel=" + (worker != null); }

    static CoastMask open(Context context, ScanOptions options, String profile) throws IOException {
        if (options.shore() != ScanOptions.Shore.AUTO) return new CoastMask(context, options, profile);
        int minApi = BuildConfig.PETIT_SHORE ? 30 : 29;
        if (android.os.Build.VERSION.SDK_INT >= minApi) {
            try {
                var mask = new CoastMask(context, options.withShore(ScanOptions.Shore.NNAPI_FP16), profile);
                // Some drivers defer compilation until the first run. Probe once
                // before the joystick is down, never switch models mid-gesture.
                try {
                    long now = SystemClock.elapsedRealtimeNanos();
                    mask.infer(now, now);
                    return mask;
                } catch (RuntimeException | Error error) {
                    mask.close();
                    throw error;
                }
            } catch (IOException | RuntimeException unavailable) {
                android.util.Log.w("MaaPetit", "NNAPI unavailable, using serial CPU scans", unavailable);
            }
        }
        return new CoastMask(context, options.withShore(ScanOptions.Shore.CPU), profile);
    }

    private CoastMask(Context context, ScanOptions tuning, String profile) throws IOException {
        provider = tuning.shore();
        if (BuildConfig.PETIT_SHORE) {
            input = logits = null;
            session = null;
            int kind = switch (provider) {
                case CPU -> NativeModel.COAST;
                case NNAPI -> NativeModel.COAST_NNAPI;
                case NNAPI_FP16 -> NativeModel.COAST_NNAPI_FP16;
                default -> throw new IllegalArgumentException("Unresolved coast provider");
            };
            compiled = new NativeModel(CoastalModels.asset(context.getAssets(), "coastal_seg.petit"), kind,
                    tuning.shoreThreads() == 0 ? 2 : tuning.shoreThreads(), profile);
        } else {
            compiled = null;
            input = tensorBuffer();
            logits = tensorBuffer();
            session = BuildConfig.ONNX.open(CoastalModels.asset(context.getAssets(),
                    "coastal_seg.onnx"), tuning, true, profile);
        }
        worker = tuning.parallel() ? Executors.newSingleThreadExecutor(r -> new Thread(r, "CoastalShore")) : null;
    }

    private static FloatBuffer tensorBuffer() {
        return ByteBuffer.allocateDirect(3 * AREA * Float.BYTES)
                .order(ByteOrder.nativeOrder()).asFloatBuffer();
    }

    record Result(byte[] mask, long startedNs, long preparedNs, long inferenceStartNs,
                  long inferredNs, long completedNs) {}

    private CompletableFuture<Result> pending;
    private boolean pairUnavailable;
    private final long[] pairTimes = new long[5];
    record Pair(Result shore, int count, long startedNs, long resolvedNs) {}

    /** Rust owns both sessions for the duration of the call, including the fence. */
    synchronized Pair paired(NativeFish fish, IntBuffer view, float[] boxes, int capacity) {
        if (closed) throw new IllegalStateException("CoastMask is closed");
        if (pairUnavailable || compiled == null || provider == ScanOptions.Shore.CPU || worker == null)
            return null;
        if (pending != null && !pending.isDone()) throw new IllegalStateException("Coast input in use");
        byte[] mask = new byte[AREA];
        long start = SystemClock.elapsedRealtimeNanos();
        int count = NativeModel.API.maapetit_coastal_pair_v1(fish.handle(), compiled.handle(),
                view, view.capacity() * Integer.BYTES, boxes, capacity, mask, mask.length, pairTimes);
        if (count == -2) {
            pairUnavailable = true;
            return null;
        }
        if (count < 0) throw new IllegalStateException("Paired coastal scan failed");
        long prepared = start + pairTimes[1];
        var shore = new Result(mask, start + pairTimes[0], prepared, prepared,
                start + pairTimes[2], start + pairTimes[3]);
        return new Pair(shore, count, start, start + pairTimes[4]);
    }

    synchronized CompletableFuture<Result> segment(IntBuffer view) {
        if (closed) throw new IllegalStateException("CoastMask is closed");
        if (pending != null && !pending.isDone()) throw new IllegalStateException("Coast input in use");
        // The thread that just produced the viewport is already running.
        // Resizing on a cold worker can take longer than both models combined.
        long started = SystemClock.elapsedRealtimeNanos();
        Pointer data = compiled == null ? Native.getDirectBufferPointer(input) : compiled.input(3 * AREA);
        if (API.maapetit_coast_input_v1(view, view.capacity() * Integer.BYTES, data, 3 * AREA) != 0) {
            throw new IllegalStateException("Invalid coast input buffers");
        }
        long prepared = SystemClock.elapsedRealtimeNanos();
        pending = worker == null ? CompletableFuture.completedFuture(infer(started, prepared))
                : CompletableFuture.supplyAsync(() -> infer(started, prepared), worker);
        return pending;
    }

    private Pointer run() {
        if (compiled != null) return compiled.run(3 * AREA);
        input.clear();
        logits.clear();
        session.segment(input, SHAPE, logits);
        return Native.getDirectBufferPointer(logits);
    }

    private synchronized Result infer(long started, long prepared) {
        if (closed) throw new IllegalStateException("CoastMask closed");
        android.os.Trace.beginSection("MaaPetit.segment");
        try {
            long inferenceStart = SystemClock.elapsedRealtimeNanos();
            Pointer scores = run();
            long inferred = SystemClock.elapsedRealtimeNanos();
            byte[] mask = new byte[AREA];
            if (API.maapetit_coast_mask_v1(scores, 3 * AREA, mask, mask.length) != 0) {
                throw new IllegalStateException("Invalid coast output buffers");
            }
            return new Result(mask, started, prepared, inferenceStart, inferred, SystemClock.elapsedRealtimeNanos());
        } finally {
            android.os.Trace.endSection();
        }
    }

    @Override public synchronized void close() {
        if (closed) return;
        closed = true;
        if (worker != null) worker.shutdown();
        if (compiled != null) compiled.close();
        else session.close();
    }
}
