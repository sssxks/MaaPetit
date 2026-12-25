package org.maapetit.agent;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import android.content.Context;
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

    // Each destination row spans 15 quarter-rows. The overlap repeats every four rows.
    private static final float[][] WEIGHTS = {
        {4f/15, 4f/15, 4f/15, 3f/15},
        {1f/15, 4f/15, 4f/15, 4f/15, 2f/15},
        {2f/15, 4f/15, 4f/15, 4f/15, 1f/15},
        {3f/15, 4f/15, 4f/15, 4f/15}
    };

    private final int[] view = new int[STRIDE * 720];
    private final FloatBuffer input = tensorBuffer();
    private final FloatBuffer logits = tensorBuffer();
    private final OrtSession session;
    private boolean closed;

    CoastMask(Context context) throws IOException, OrtException {
        try (var stream = new DataInputStream(context.getAssets().open("coastal_seg.onnx"));
             var options = new OrtSession.SessionOptions()) {
            // Android AssetInputStream reports the remaining asset length.
            byte[] model = new byte[stream.available()];
            stream.readFully(model);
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
        preprocess(view, input);
        var env = OrtEnvironment.getEnvironment();
        try (var images = OnnxTensor.createTensor(env, input, SHAPE);
             var output = OnnxTensor.createTensor(env, logits, SHAPE);
             var result = session.run(Collections.singletonMap("images", images),
                     Collections.singletonMap("logits", output))) {
            return classify(logits);
        }
    }

    // Match INTER_AREA on bytes before blobFromImage converts to planar RGB.
    private static void preprocess(int[] view, FloatBuffer input) {
        for (int y = 0; y < HEIGHT; y++) {
            float[] weights = WEIGHTS[y % 4];
            int top = (y * 15 / 4) * STRIDE;
            for (int x = 0; x < WIDTH; x++) {
                float red = 0, green = 0, blue = 0;
                int row = top + x * 4;
                for (float weight : weights) {
                    int r = 0, g = 0, b = 0;
                    for (int k = 0; k < 4; k++) {
                        int pixel = view[row + k];
                        r += (pixel >>> 16) & 255;
                        g += (pixel >>> 8) & 255;
                        b += pixel & 255;
                    }
                    red += r * (weight * 0.25f);
                    green += g * (weight * 0.25f);
                    blue += b * (weight * 0.25f);
                    row += STRIDE;
                }
                int i = y * WIDTH + x;
                input.put(i, (float) Math.rint(red) / 255f);
                input.put(i + AREA, (float) Math.rint(green) / 255f);
                input.put(i + 2 * AREA, (float) Math.rint(blue) / 255f);
            }
        }
    }

    private static byte[] classify(FloatBuffer logits) {
        byte[] mask = new byte[AREA];
        for (int i = 0; i < AREA; i++) {
            float land = logits.get(i);
            float ocean = logits.get(i + AREA);
            float pier = logits.get(i + 2 * AREA);
            if (pier > land && pier > ocean) mask[i] = 2;
            else if (ocean > land) mask[i] = 1;
        }
        return mask;
    }

    @Override public synchronized void close() throws OrtException {
        if (closed) return;
        closed = true;
        session.close();
    }
}
