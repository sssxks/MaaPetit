package org.maapetit.agent;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Rect;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;

/** Transient crops only. Some fish show the toast without ever showing a reel. */
final class CatchSheet implements AutoCloseable {
    private final Bitmap image = Bitmap.createBitmap(240, 18 * 90, Bitmap.Config.ARGB_8888);
    private final Canvas canvas = new Canvas(image);
    private final Rect source = new Rect(0, 285, 240, 375);
    private int rows;
    private long last;

    void reset() {
        image.eraseColor(0);
        last = 0;
        rows = 0;
    }

    void early(Bitmap frame, long now) {
        if (rows < 8 && now - last >= 240) {
            add(frame);
            last = now;
        }
    }

    void add(Bitmap frame) {
        canvas.drawBitmap(frame, source, new Rect(0, rows * 90, 240, (rows + 1) * 90), null);
        rows++;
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
