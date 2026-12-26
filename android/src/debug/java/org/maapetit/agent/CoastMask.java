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

/** Low-resolution coastal classes in desktop viewport coordinates. */
final class CoastMask implements AutoCloseable {
    private static final int WIDTH = 320, HEIGHT = 192, AREA = WIDTH * HEIGHT;
    private static final int STRIDE = 1280;
    private static final long[] SHAPE = {1, 3, HEIGHT, WIDTH};

    interface Agent extends Library {
        int maapetit_coast_input_v1(int[] view, int bytes, Pointer input, int capacity);
        int maapetit_coast_mask_v1(Pointer logits, int count, byte[] mask, int capacity);
    }
    private static final Agent API = Native.load("petit_agent", Agent.class);

    private final int[] view = new int[STRIDE * 720];
    private final FloatBuffer input = tensorBuffer();
    private final FloatBuffer logits = tensorBuffer();
    private final OrtSession session;
    private boolean closed;

    CoastMask(Context context) throws IOException, OrtException {
        this(context, null);
    }

    String finishProfile() throws OrtException { return session.endProfiling(); }

    CoastMask(Context context, String profile) throws IOException, OrtException {
        try (var stream = new DataInputStream(context.getAssets().open("coastal_seg.onnx"));
             var options = new OrtSession.SessionOptions()) {
            // Android AssetInputStream reports the remaining asset length.
            byte[] model = new byte[stream.available()];
            stream.readFully(model);
            if (profile != null) options.enableProfiling(profile);
            options.setIntraOpNumThreads(2);
            session = OrtEnvironment.getEnvironment().createSession(model, options);
        }
    }

    private static FloatBuffer tensorBuffer() {
        return ByteBuffer.allocateDirect(3 * AREA * Float.BYTES)
                .order(ByteOrder.nativeOrder()).asFloatBuffer();
    }

    /** Returns a fresh 320x192 row-major mask: land 0, ocean 1, pier 2. */
    synchronized byte[] segment(CoastalCore core) throws Exception {
        if (closed) throw new IllegalStateException("CoastMask is closed");
        core.desktopView(view);
        input.clear();
        logits.clear();
        if (API.maapetit_coast_input_v1(view, view.length * Integer.BYTES,
                Native.getDirectBufferPointer(input), input.capacity()) != 0) {
            throw new IllegalStateException("Invalid coast input buffers");
        }
        var env = OrtEnvironment.getEnvironment();
        try (var images = OnnxTensor.createTensor(env, input, SHAPE);
             var output = OnnxTensor.createTensor(env, logits, SHAPE);
             var result = session.run(Collections.singletonMap("images", images),
                     Collections.singletonMap("logits", output))) {
            byte[] mask = new byte[AREA];
            if (API.maapetit_coast_mask_v1(Native.getDirectBufferPointer(logits),
                    logits.capacity(), mask, mask.length) != 0) {
                throw new IllegalStateException("Invalid coast output buffers");
            }
            return mask;
        }
    }

    @Override public synchronized void close() throws OrtException {
        if (closed) return;
        closed = true;
        session.close();
    }
}
