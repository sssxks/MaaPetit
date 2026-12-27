package org.maapetit.agent;

import android.content.Context;
import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

/** Low-resolution coastal classes in desktop viewport coordinates. */
final class CoastMask implements AutoCloseable {
    private static final int WIDTH = 320, HEIGHT = 192, AREA = WIDTH * HEIGHT;
    private static final long[] SHAPE = {1, 3, HEIGHT, WIDTH};

    interface Agent extends Library {
        int maapetit_coast_input_v1(int[] view, int bytes, Pointer input, int capacity);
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

    String configuration() { return "shore=" + (compiled != null ? "PETIT_" + provider : provider) + " parallel=" + (worker != null); }

    static CoastMask open(Context context, ScanOptions options, String profile) throws IOException {
        if (options.shore() != ScanOptions.Shore.AUTO) return new CoastMask(context, options, profile);
        int minApi = BuildConfig.PETIT_SHORE ? 30 : 29;
        if (android.os.Build.VERSION.SDK_INT >= minApi && (!BuildConfig.PETIT_SHORE || BuildConfig.PETIT_NNAPI)) {
            try {
                var mask = new CoastMask(context, options.withShore(ScanOptions.Shore.NNAPI_FP16), profile);
                // Some drivers defer compilation until the first run. Probe once
                // before the joystick is down, never switch models mid-gesture.
                try {
                    mask.infer();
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
            boolean cpu = provider == ScanOptions.Shore.CPU;
            if (!cpu && !BuildConfig.PETIT_NNAPI) throw new IOException("Missing NNAPI coast plan");
            int kind = switch (provider) {
                case CPU -> NativeModel.COAST;
                case NNAPI -> NativeModel.COAST_NNAPI;
                case NNAPI_FP16 -> NativeModel.COAST_NNAPI_FP16;
                default -> throw new IllegalArgumentException("Unresolved coast provider");
            };
            compiled = new NativeModel(CoastalModels.asset(context.getAssets(),
                    cpu ? "coastal_seg.petit" : "coastal_seg.nn"), kind,
                    tuning.shoreThreads() == 0 ? 2 : tuning.shoreThreads(), profile);
        } else {
            compiled = null;
            input = tensorBuffer();
            logits = tensorBuffer();
            session = BuildConfig.ONNX.open(CoastalModels.asset(context.getAssets(),
                    "coastal_seg.onnx"), tuning, true, profile);
        }
        worker = tuning.parallel() ? Executors.newSingleThreadExecutor() : null;
    }

    private static FloatBuffer tensorBuffer() {
        return ByteBuffer.allocateDirect(3 * AREA * Float.BYTES)
                .order(ByteOrder.nativeOrder()).asFloatBuffer();
    }

    record Result(byte[] mask, long completedNs) {}

    /** Prepare the private input before handing the viewport to fish detection. */
    synchronized Future<Result> segment(int[] view) {
        if (closed) throw new IllegalStateException("CoastMask is closed");
        Pointer data = compiled == null ? Native.getDirectBufferPointer(input) : compiled.input(3 * AREA);
        if (API.maapetit_coast_input_v1(view, view.length * Integer.BYTES, data, 3 * AREA) != 0) {
            throw new IllegalStateException("Invalid coast input buffers");
        }
        if (worker == null) return CompletableFuture.completedFuture(infer());
        return worker.submit(this::infer);
    }

    private Pointer run() {
        if (compiled != null) return compiled.run(3 * AREA);
        input.clear();
        logits.clear();
        session.segment(input, SHAPE, logits);
        return Native.getDirectBufferPointer(logits);
    }

    private synchronized Result infer() {
        if (closed) throw new IllegalStateException("CoastMask closed");
        android.os.Trace.beginSection("MaaPetit.segment");
        try {
            byte[] mask = new byte[AREA];
            if (API.maapetit_coast_mask_v1(run(), 3 * AREA, mask, mask.length) != 0) {
                throw new IllegalStateException("Invalid coast output buffers");
            }
            return new Result(mask, android.os.SystemClock.elapsedRealtimeNanos());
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
