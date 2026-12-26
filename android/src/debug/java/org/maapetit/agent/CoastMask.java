package org.maapetit.agent;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import android.content.Context;
import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.io.DataInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.Collections;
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

    private final FloatBuffer input = tensorBuffer();
    private final FloatBuffer logits = tensorBuffer();
    private final OrtSession session;
    private final ExecutorService worker;
    private boolean closed;

    String finishProfile() throws OrtException { return session.endProfiling(); }

    private final ScanOptions.Shore provider;

    String configuration() { return "shore=" + provider + " parallel=" + (worker != null); }

    static CoastMask open(Context context, ScanOptions options, String profile) throws IOException, OrtException {
        if (options.shore() != ScanOptions.Shore.AUTO) return new CoastMask(context, options, profile);
        if (android.os.Build.VERSION.SDK_INT >= 29
                && OrtEnvironment.getAvailableProviders().contains(ai.onnxruntime.OrtProvider.NNAPI)) {
            try {
                var mask = new CoastMask(context, options.withShore(ScanOptions.Shore.NNAPI_FP16), profile);
                // Some drivers defer compilation until the first run. Probe once
                // before the joystick is down, never switch models mid-gesture.
                try {
                    mask.infer();
                    return mask;
                } catch (OrtException | RuntimeException | Error error) {
                    mask.close();
                    throw error;
                }
            } catch (OrtException | UnsupportedOperationException unavailable) {
                android.util.Log.w("MaaPetit", "NNAPI unavailable, using serial CPU scans", unavailable);
            }
        }
        return new CoastMask(context, options.withShore(ScanOptions.Shore.CPU), profile);
    }

    private CoastMask(Context context, ScanOptions tuning, String profile) throws IOException, OrtException {
        provider = tuning.shore();
        try (var stream = new DataInputStream(context.getAssets().open("coastal_seg.onnx"));
             var options = new OrtSession.SessionOptions()) {
            // Android AssetInputStream reports the remaining asset length.
            byte[] model = new byte[stream.available()];
            stream.readFully(model);
            if (profile != null) options.enableProfiling(profile);
            tuning.configureShore(options);
            session = OrtEnvironment.getEnvironment().createSession(model, options);
        }
        worker = tuning.parallel() ? Executors.newSingleThreadExecutor() : null;
    }

    private static FloatBuffer tensorBuffer() {
        return ByteBuffer.allocateDirect(3 * AREA * Float.BYTES)
                .order(ByteOrder.nativeOrder()).asFloatBuffer();
    }

    record Result(byte[] mask, long completedNs) {}

    /** Prepare the private input before handing the viewport to fish detection. */
    synchronized Future<Result> segment(int[] view) throws OrtException {
        if (closed) throw new IllegalStateException("CoastMask is closed");
        input.clear();
        logits.clear();
        if (API.maapetit_coast_input_v1(view, view.length * Integer.BYTES,
                Native.getDirectBufferPointer(input), input.capacity()) != 0) {
            throw new IllegalStateException("Invalid coast input buffers");
        }
        if (worker == null) return CompletableFuture.completedFuture(infer());
        return worker.submit(this::infer);
    }

    private synchronized Result infer() throws OrtException {
        if (closed) throw new IllegalStateException("CoastMask closed");
        var env = OrtEnvironment.getEnvironment();
        android.os.Trace.beginSection("MaaPetit.segment");
        try (var images = OnnxTensor.createTensor(env, input, SHAPE);
             var output = OnnxTensor.createTensor(env, logits, SHAPE);
             var result = session.run(Collections.singletonMap("images", images),
                     Collections.singletonMap("logits", output))) {
            byte[] mask = new byte[AREA];
            if (API.maapetit_coast_mask_v1(Native.getDirectBufferPointer(logits),
                    logits.capacity(), mask, mask.length) != 0) {
                throw new IllegalStateException("Invalid coast output buffers");
            }
            return new Result(mask, android.os.SystemClock.elapsedRealtimeNanos());
        } finally {
            android.os.Trace.endSection();
        }
    }

    @Override public synchronized void close() throws OrtException {
        if (closed) return;
        closed = true;
        if (worker != null) worker.shutdown();
        session.close();
    }
}
