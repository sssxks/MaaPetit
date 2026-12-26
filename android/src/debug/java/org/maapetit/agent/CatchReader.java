package org.maapetit.agent;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import android.content.res.AssetManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Collections;

/** Reads a vertical stack of left-hand catch notifications from one catch. */
public final class CatchReader implements AutoCloseable {
    static final int WIDTH = 416;
    private static final int ROW = 90;
    private static final int OCR_HEIGHT = 48, MAX_WIDTH = WIDTH * 2;
    private final NativeModel compiled;
    private final OrtSession session;
    private final String inputName;
    interface Agent extends Library {
        Pointer maapetit_catch_new_v1(byte[] names, int namesLen, byte[] keys, int keysLen);
        int maapetit_catch_bounds_v1(int[] band, int count, int[] bounds);
        int maapetit_catch_recognize_v1(Pointer model, Pointer reader, int[] pixels, int count, int width);
        void maapetit_catch_reset_v1(Pointer reader);
        int maapetit_catch_vote_v1(Pointer reader, FloatBuffer scores, int count, int classes, int width);
        Pointer maapetit_catch_result_v1(Pointer reader);
        Pointer maapetit_catch_settled_v1(Pointer reader);
        void maapetit_catch_free_v1(Pointer reader);
    }

    private static final Agent API = Native.load("petit_agent", Agent.class);
    private final Pointer reader;
    private final int[] band = new int[WIDTH * 17], bounds = new int[4];
    private FloatBuffer scoreCopy;
    private final Bitmap scaled = BuildConfig.PETIT_REC ? null : Bitmap.createBitmap(MAX_WIDTH, OCR_HEIGHT, Bitmap.Config.ARGB_8888);
    private final Canvas canvas = scaled == null ? null : new Canvas(scaled);
    private final Paint filter = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final Rect source = new Rect(), target = new Rect();
    private final int[] pixels = new int[BuildConfig.PETIT_REC ? WIDTH * 24 : MAX_WIDTH * OCR_HEIGHT];
    private final FloatBuffer input;
    private boolean closed;

    public CatchReader(AssetManager assets) throws IOException, OrtException {
        this(assets, null);
    }

    CatchReader(AssetManager assets, String profile) throws IOException, OrtException {
        byte[] names = asset(assets, "fish_names.txt");
        byte[] keys = asset(assets, "keys.txt");
        reader = API.maapetit_catch_new_v1(names, names.length, keys, keys.length);
        if (reader == null) throw new IOException("Invalid catch OCR assets");
        try {
            if (BuildConfig.PETIT_REC) {
                session = null;
                inputName = null;
                input = null;
                compiled = new NativeModel(asset(assets, "rec.petit"), NativeModel.TEXT_LINE, 3, profile);
            } else {
                compiled = null;
                input = ByteBuffer.allocateDirect(3 * pixels.length * Float.BYTES)
                        .order(ByteOrder.nativeOrder()).asFloatBuffer();
                try (OrtSession.SessionOptions options = new OrtSession.SessionOptions()) {
                    session = OrtEnvironment.getEnvironment().createSession(asset(assets, "rec.onnx"), options);
                    inputName = session.getInputNames().iterator().next();
                }
            }
        } catch (IOException | OrtException | RuntimeException | Error failure) {
            API.maapetit_catch_free_v1(reader);
            throw failure;
        }
    }

    private static byte[] asset(AssetManager assets, String path) throws IOException {
        try (InputStream stream = assets.open(path)) {
            ByteArrayOutputStream data = new ByteArrayOutputStream();
            byte[] chunk = new byte[16384];
            for (int n; (n = stream.read(chunk)) != -1;) data.write(chunk, 0, n);
            return data.toByteArray();
        }
    }

    /** Each row votes at most once. Reject conflicting confirmations and isolated hits. */
    public String read(Bitmap sheet) throws OrtException {
        return read(sheet, 0, sheet.getHeight() / ROW, true);
    }

    /** Submit each row once. A partial sheet needs the stronger live verdict. */
    synchronized String read(Bitmap sheet, int first, int end, boolean complete) throws OrtException {
        if (closed) throw new IllegalStateException("CatchReader closed");
        int width = sheet.getWidth();
        if ((width != WIDTH && width != 240) || sheet.getHeight() % ROW != 0)
            throw new IllegalArgumentException("Expected stacked 416x90 or legacy 240x90 toast crops");
        if (width < WIDTH) java.util.Arrays.fill(band, 0);
        if (first == 0) API.maapetit_catch_reset_v1(reader);
        for (int top = first * ROW; top < end * ROW; top += ROW) {
            sheet.getPixels(band, 0, WIDTH, 0, top + 44, width, 17);
            int found = API.maapetit_catch_bounds_v1(band, band.length, bounds);
            if (found < 0) throw new IllegalStateException("Invalid toast band");
            if (found == 0 || bounds[2] > width) continue;
            source.set(bounds[0], top + bounds[1], bounds[2], top + bounds[3]);
            if (vote(sheet)) return null;
        }
        Pointer name = complete ? API.maapetit_catch_result_v1(reader) : API.maapetit_catch_settled_v1(reader);
        return name == null ? null : name.getString(0, StandardCharsets.UTF_8.name());
    }

    /** Returns true when conflicting confirmations end the read early. */
    private boolean vote(Bitmap sheet) throws OrtException {
        if (compiled != null) {
            sheet.getPixels(pixels, 0, source.width(), source.left, source.top, source.width(), source.height());
            return conflict(API.maapetit_catch_recognize_v1(compiled.handle(), reader,
                    pixels, source.width() * source.height(), source.width()));
        }
        int width = source.width() * 2;
        target.set(0, 0, width, OCR_HEIGHT);
        canvas.drawBitmap(sheet, source, target, filter);
        scaled.getPixels(pixels, 0, width, 0, 0, width, OCR_HEIGHT);
        // PaddleOCR expects planar BGR in [-1, 1].
        input.clear();
        for (int shift = 0; shift <= 16; shift += 8) {
            for (int i = 0; i < width * OCR_HEIGHT; i++)
                input.put(((pixels[i] >> shift) & 255) / 127.5f - 1);
        }
        input.flip();
        long[] shape = {1, 3, OCR_HEIGHT, width};
        try (OnnxTensor tensor = OnnxTensor.createTensor(OrtEnvironment.getEnvironment(), input, shape);
             OrtSession.Result result = session.run(Collections.singletonMap(inputName, tensor))) {
            OnnxTensor output = (OnnxTensor) result.get(0);
            FloatBuffer scores = directScores(output.getFloatBuffer());
            return conflict(API.maapetit_catch_vote_v1(reader, scores, scores.remaining(),
                    Math.toIntExact(output.getInfo().getShape()[2]), source.width()));
        }
    }

    private static boolean conflict(int status) {
        if (status == -2) throw new IllegalStateException("OCR keys do not match recognizer");
        if (status < 0) throw new IllegalStateException("Invalid catch OCR scores");
        return status == 1;
    }

    String finishProfile() throws IOException {
        return compiled.finishProfile();
    }

    // JNA borrows a direct buffer for the call. Slice so its base is the
    // first remaining score, and copy heap or non-native-order ORT results.
    private FloatBuffer directScores(FloatBuffer scores) {
        if (scores.isDirect() && scores.order() == ByteOrder.nativeOrder()) return scores.slice();
        int count = scores.remaining();
        if (scoreCopy == null || scoreCopy.capacity() < count) {
            scoreCopy = ByteBuffer.allocateDirect(Math.multiplyExact(count, Float.BYTES))
                    .order(ByteOrder.nativeOrder()).asFloatBuffer();
        }
        scoreCopy.clear();
        scoreCopy.put(scores);
        scoreCopy.flip();
        return scoreCopy;
    }

    @Override public synchronized void close() throws OrtException {
        if (closed) return;
        closed = true;
        API.maapetit_catch_free_v1(reader);
        if (scaled != null) scaled.recycle();
        if (compiled != null) compiled.close();
        if (session != null) session.close();
    }
}
