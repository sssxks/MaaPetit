package org.maapetit.agent;

import android.app.UiAutomation;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.PixelFormat;
import android.graphics.Point;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.Image;
import android.media.ImageReader;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Display;
import androidx.annotation.RequiresApi;

/** Non-secure, downscaled display output for a foreground game test. */
@RequiresApi(29)
final class MirrorCapture implements AutoCloseable {
    static final class Unavailable extends IllegalStateException {
        Unavailable(String message) { super(message); }
        Unavailable(Throwable cause) { super("无法创建游戏镜像", cause); }
    }

    private static final int WIDTH = 1280, HEIGHT = 576;
    enum Pixels { DIRECT, BITMAP, VERIFY }
    private final Pixels copy;
    private final CoastalCore reference;
    private final ImageReader reader;
    private final VirtualDisplay mirror;
    private final Display source;
    private final Point size = new Point();
    private Image latest;
    private long delivered, sequence;
    private static final long MAX_AGE_NS = 60_000_000;
    private boolean closed;
    private Bitmap scratch;

    MirrorCapture(Context context, UiAutomation ui, Pixels copy) {
        this.copy = copy;
        reference = copy == Pixels.VERIFY ? new CoastalCore() : null;
        var manager = context.getSystemService(DisplayManager.class);
        source = manager.getDisplay(Display.DEFAULT_DISPLAY);
        checkSize();
        int dpi = Math.round(context.getResources().getDisplayMetrics().densityDpi * WIDTH / 2400f);
        reader = ImageReader.newInstance(WIDTH, HEIGHT, PixelFormat.RGBA_8888, 4);
        VirtualDisplay created = null;
        try {
            // The instrumentation shell can mirror non-secure content. Do not
            // retain shell identity while processing frames or injecting input.
            ui.adoptShellPermissionIdentity("android.permission.CAPTURE_VIDEO_OUTPUT");
            try {
                created = manager.createVirtualDisplay("MaaPetit", WIDTH, HEIGHT, dpi,
                        reader.getSurface(), DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR);
            } catch (SecurityException | UnsupportedOperationException unsupported) {
                throw new Unavailable(unsupported);
            } finally {
                ui.dropShellPermissionIdentity();
            }
            mirror = created;
            if (mirror == null) throw new Unavailable("无法创建游戏镜像");
            reader.setOnImageAvailableListener(this::available, new Handler(Looper.getMainLooper()));
        } catch (RuntimeException | Error failure) {
            if (created != null) created.release();
            reader.close();
            throw failure;
        }
    }

    @SuppressWarnings("deprecation")
    private void checkSize() {
        source.getRealSize(size);
        if (size.x != 2400 || size.y != 1080)
            throw new IllegalStateException("需要 2400×1080 横屏画面");
    }

    private synchronized void available(ImageReader reader) {
        if (closed) return;
        Image image = reader.acquireLatestImage();
        if (image == null) return;
        if (latest != null) latest.close();
        latest = image;
        delivered = SystemClock.elapsedRealtimeNanos();
        sequence++;
        notifyAll();
    }

    record Frame(Image image, long delivered, long sequence) implements AutoCloseable {
        @Override public void close() { image.close(); }
    }

    /** Discard delivered and queued images at a gesture boundary. */
    synchronized void discard() {
        if (latest != null) {
            latest.close();
            latest = null;
        }
        Image queued = reader.acquireLatestImage();
        if (queued != null) queued.close();
    }

    synchronized Frame take() {
        checkSize();
        long deadline = SystemClock.uptimeMillis() + 1500;
        long cutoff = SystemClock.elapsedRealtimeNanos() - MAX_AGE_NS;
        while (!closed && (latest == null || delivered < cutoff)) {
            long left = deadline - SystemClock.uptimeMillis();
            if (left <= 0) throw new Unavailable("等待游戏镜像超时");
            try {
                wait(left);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IllegalStateException("停止取帧", e);
            }
        }
        if (closed) throw new IllegalStateException("镜像已关闭");
        var result = new Frame(latest, delivered, sequence);
        latest = null;
        return result;
    }

    private static Image.Plane pixels(Image image) {
        var plane = image.getPlanes()[0];
        if (plane.getRowStride() != WIDTH * 4 || plane.getPixelStride() != 4)
            throw new Unavailable("不支持的镜像像素格式");
        return plane;
    }

    void read(Image image, CoastalCore core) {
        boolean copied = copy != Pixels.BITMAP && core.readOpaque(pixels(image).getBuffer());
        if (reference != null) {
            if (!copied) throw new IllegalStateException("No opaque mirror plane");
            reference.read(bitmap(image));
            if (!java.util.Arrays.equals(core.pixels(), reference.pixels()))
                throw new IllegalStateException("Mirror pixels differ from bitmap");
        }
        if (!copied) core.read(bitmap(image));
    }

    Bitmap bitmap(Image image) {
        var plane = pixels(image);
        if (scratch == null) scratch = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888);
        scratch.copyPixelsFromBuffer(plane.getBuffer());
        return scratch;
    }

    @Override public synchronized void close() {
        closed = true;
        notifyAll();
        if (latest != null) latest.close();
        mirror.release();
        reader.close();
    }
}
