package org.maapetit.agent;

import android.graphics.Bitmap;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/** Explicit field diagnostics only. No account footer or currency header.
 * Cap entries as well as dimensions and overwrite the previous trace. */
final class ShopTrace implements AutoCloseable {
    private final ZipOutputStream archive;
    private final Bitmap crop = Bitmap.createBitmap(896, 432, Bitmap.Config.ARGB_8888);
    private int pos;

    ShopTrace(File cache) throws IOException {
        archive = new ZipOutputStream(new FileOutputStream(new File(cache, "glenn.zip")));
        archive.setLevel(0);
    }

    void add(int[] data, int x, int y, int endY) throws IOException {
        if (pos >= 64) return;
        crop.setPixels(data, 60 * 1280 + 300, 1280, 0, 0, 896, 432);
        archive.putNextEntry(new ZipEntry((pos++) + "-" + x + "-" + y + "-" + endY + ".png"));
        if (!crop.compress(Bitmap.CompressFormat.PNG, 100, archive)) throw new IOException();
        archive.closeEntry();
    }

    @Override public void close() throws IOException {
        crop.recycle();
        archive.close();
    }
}
