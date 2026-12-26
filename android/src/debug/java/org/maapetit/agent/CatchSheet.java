package org.maapetit.agent;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Rect;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;

/** Transient crops only. Some fish show the toast without ever showing a reel. */
final class CatchSheet implements AutoCloseable {
    private final Bitmap image = Bitmap.createBitmap(CatchReader.WIDTH, 18 * 90, Bitmap.Config.ARGB_8888);
    private final Canvas canvas = new Canvas(image);
    private final Rect source = new Rect(0, 285, CatchReader.WIDTH, 375);
    // OCR votes are order-independent. Keep the tail of the reel animation
    // in a ring and reserve a separate region for the ten post-release crops.
    private static final int RECENT = 8;
    private int next, rows = RECENT;
    private long last;

    void reset() {
        image.eraseColor(0);
        last = 0;
        next = 0;
        rows = RECENT;
    }

    void early(Bitmap frame, long now) {
        if (now - last >= 240) {
            write(frame, next);
            next = (next + 1) % RECENT;
            last = now;
        }
    }

    void add(Bitmap frame) {
        write(frame, rows++);
    }

    private void write(Bitmap frame, int row) {
        canvas.drawBitmap(frame, source, new Rect(0, row * 90, CatchReader.WIDTH, (row + 1) * 90), null);
    }

    String read(CatchReader reader) throws ai.onnxruntime.OrtException {
        return reader.read(image);
    }

    void save(File path) throws IOException {
        try (FileOutputStream output = new FileOutputStream(path)) {
            if (!image.compress(Bitmap.CompressFormat.PNG, 100, output)) {
                throw new IOException("Could not write result");
            }
        }
    }

    @Override public void close() { image.recycle(); }
}
