package org.maapetit.agent;

import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.MotionEvent;
import android.view.accessibility.AccessibilityNodeInfo;

/** Calibrated for the default 2400x1080 landscape HUD. */
final class TouchGame extends CastSession {
    private final UiAutomation ui;

    TouchGame(UiAutomation ui) { this.ui = ui; }

    boolean inForeground() {
        AccessibilityNodeInfo root = ui.getRootInActiveWindow();
        return root != null && "com.HoYoverse.Planet".equals(String.valueOf(root.getPackageName()));
    }

    static final class LostFocus extends IllegalStateException {
        LostFocus() { super("请将星布谷地切到前台"); }
    }

    void requireGame() {
        AccessibilityNodeInfo root = ui.getRootInActiveWindow();
        // An accessibility snapshot may be absent during a window transition.
        // Wait without injecting input. A known foreign package stops immediately.
        for (int i = 0; root == null && i < 3; i++) {
            SystemClock.sleep(50);
            root = ui.getRootInActiveWindow();
        }
        if (root == null || !"com.HoYoverse.Planet".equals(String.valueOf(root.getPackageName())))
            throw new LostFocus();
    }

    int freshGear(CoastalCore core) {
        // A cold model invocation can outlive the frame that authorized aiming.
        discardMirror();
        read(core);
        return core.gearHud(false);
    }

    record Capture(long start, long checked, long acquired, long scaled, long readable, long delivered,
            long imageTimestamp, long sequence) {}
    private Capture timing;
    private MirrorCapture mirror;

    @androidx.annotation.RequiresApi(29)
    void mirror(android.content.Context context, MirrorCapture.Pixels pixels) {
        mirror = new MirrorCapture(context, ui, pixels);
        try {
            // Probe the format and first delivery before any input is possible.
            frame();
        } catch (RuntimeException | Error failure) {
            mirror.close();
            mirror = null;
            throw failure;
        }
    }

    boolean streaming() { return mirror != null; }

    private void discardMirror() {
        if (android.os.Build.VERSION.SDK_INT >= 29 && mirror != null) mirror.discard();
    }

    Capture timing() { return timing; }

    @Override void read(CoastalCore core) {
        if (android.os.Build.VERSION.SDK_INT < 29 || mirror == null) {
            super.read(core);
            return;
        }
        try (var frame = takeMirror()) {
            mirror.read(frame.image(), core);
        }
    }

    @androidx.annotation.RequiresApi(29)
    private MirrorCapture.Frame takeMirror() {
        long start = SystemClock.elapsedRealtimeNanos();
        requireGame();
        long checked = SystemClock.elapsedRealtimeNanos();
        var frame = mirror.take();
        long acquired = SystemClock.elapsedRealtimeNanos();
        timing = new Capture(start, checked, acquired, acquired, acquired, frame.delivered(),
                frame.image().getTimestamp(), frame.sequence());
        return frame;
    }

    @Override Bitmap capture() {
        if (android.os.Build.VERSION.SDK_INT >= 29 && mirror != null) {
            try (var frame = takeMirror()) { return mirror.bitmap(frame.image()); }
        }
        long start = SystemClock.elapsedRealtimeNanos();
        requireGame();
        long checked = SystemClock.elapsedRealtimeNanos();
        Bitmap image = ui.takeScreenshot();
        long acquired = SystemClock.elapsedRealtimeNanos();
        if (image == null) throw new IllegalStateException("截图失败");
        try {
            if (image.getWidth() != 2400 || image.getHeight() != 1080) {
                throw new IllegalStateException("需要 2400×1080 横屏画面");
            }
            Bitmap small = Bitmap.createScaledBitmap(image, 1280, 576, true);
            long scaled = SystemClock.elapsedRealtimeNanos();
            if (small.getConfig() == Bitmap.Config.HARDWARE) {
                Bitmap hardware = small;
                try {
                    small = hardware.copy(Bitmap.Config.ARGB_8888, false);
                } finally {
                    hardware.recycle();
                }
            }
            timing = new Capture(start, checked, acquired, scaled, SystemClock.elapsedRealtimeNanos(), acquired, 0, 0);
            return small;
        } finally {
            image.recycle();
        }
    }

    @Override long now() { return SystemClock.uptimeMillis(); }
    @Override void delay(long millis) { SystemClock.sleep(millis); }

    // One lease covers both pointers. The timer runs independently of inference.
    private final java.util.concurrent.ScheduledExecutorService timer =
            java.util.concurrent.Executors.newSingleThreadScheduledExecutor();
    private java.util.concurrent.ScheduledFuture<?> expiry;
    private long stickDown, generation;
    private int stickX, stickY;
    private boolean moving, expired, panning;
    private final MotionEvent.PointerProperties[] properties = {finger(0), finger(1)};
    private final MotionEvent.PointerCoords[] coords = {
        new MotionEvent.PointerCoords(), new MotionEvent.PointerCoords()
    };

    private static MotionEvent.PointerProperties finger(int id) {
        var props = new MotionEvent.PointerProperties();
        props.id = id;
        props.toolType = MotionEvent.TOOL_TYPE_FINGER;
        return props;
    }

    @Override void move(int x, int y, int endX, int endY, int leaseMs) {
        requireGame();
        updateStick(x, y, endX, endY, leaseMs);
    }

    private synchronized void updateStick(int x, int y, int endX, int endY, int leaseMs) {
        if (expired) throw new IllegalStateException("移动超时，已松开摇杆");
        endPan();
        if (!moving) {
            stickDown = now();
            stickX = x;
            stickY = y;
            moving = true;
            emit(stickDown, MotionEvent.ACTION_DOWN, x, y);
        }
        renew(leaseMs);
        if (stickX != endX || stickY != endY) {
            stickX = endX;
            stickY = endY;
            emit(stickDown, MotionEvent.ACTION_MOVE, endX, endY);
        }
    }

    private void renew(int leaseMs) {
        if (expiry != null) expiry.cancel(false);
        long token = ++generation;
        expiry = timer.schedule(() -> expire(token), leaseMs, java.util.concurrent.TimeUnit.MILLISECONDS);
    }

    @Override synchronized void pan(int x, int y, int panX, int panY, int leaseMs) {
        requireGame();
        if (expired || !moving) throw new IllegalStateException("摇杆已松开，停止转向");
        renew(leaseMs);
        stickX = x;
        stickY = y;
        coords[1].x = panX;
        coords[1].y = panY;
        int action = panning ? MotionEvent.ACTION_MOVE
                : MotionEvent.ACTION_POINTER_DOWN | (1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT);
        emitPair(action);
        panning = true;
    }

    private void endPan() {
        if (!panning) return;
        emitPair(MotionEvent.ACTION_POINTER_UP | (1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT));
        panning = false;
    }

    private void emitPair(int action) {
        coords[0].x = stickX;
        coords[0].y = stickY;
        coords[0].size = coords[1].size = 1;
        coords[0].pressure = coords[1].pressure = 1;
        inject(MotionEvent.obtain(stickDown, now(), action, 2, properties, coords,
                0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0));
    }

    private synchronized void expire(long token) {
        if (generation != token || !moving) return;
        expired = true;
        finishStick(MotionEvent.ACTION_CANCEL);
    }

    private void finishStick(int action) {
        if (!moving) return;
        generation++;
        if (expiry != null) expiry.cancel(false);
        try {
            if (panning && action == MotionEvent.ACTION_CANCEL) {
                emitPair(action);
            } else {
                endPan();
                emit(stickDown, action, stickX, stickY);
            }
        } finally {
            moving = panning = false;
        }
    }

    synchronized void stopMoving() {
        if (expired) throw new IllegalStateException("移动超时，已松开摇杆");
        if (moving) {
            requireGame();
            finishStick(MotionEvent.ACTION_UP);
        }
    }

    @Override public synchronized void close() {
        try {
            finishStick(MotionEvent.ACTION_CANCEL);
        } finally {
            timer.shutdownNow();
            try {
                super.close();
            } finally {
                if (android.os.Build.VERSION.SDK_INT >= 29 && mirror != null) mirror.close();
            }
        }
    }

    void tap(int x, int y, int duration) {
        requireGame();
        long down = now();
        emit(down, MotionEvent.ACTION_DOWN, x, y);
        boolean released = false;
        try {
            delay(Math.max(0, duration - (now() - down)));
            requireGame();
            emit(down, MotionEvent.ACTION_UP, x, y);
            released = true;
        } finally {
            if (!released) emit(down, MotionEvent.ACTION_CANCEL, x, y);
        }
    }

    @Override void swipe(int x, int y, int endX, int endY, int duration, int hold) {
        requireGame();
        long down = now();
        emit(down, MotionEvent.ACTION_DOWN, x, y);
        boolean released = false;
        try {
            while (true) {
                delay(24);
                requireGame();
                float t = Math.min(1f, (now()-down)/(float)duration);
                emit(down, MotionEvent.ACTION_MOVE, x + Math.round(t*(endX-x)), y + Math.round(t*(endY-y)));
                if (t >= 1) break;
            }
            for (int left = hold; left > 0; left -= 80) {
                delay(Math.min(80, left));
                requireGame();
            }
            emit(down, MotionEvent.ACTION_UP, endX, endY);
            released = true;
        } finally {
            if (!released) emit(down, MotionEvent.ACTION_CANCEL, endX, endY);
        }
    }

    @Override void emit(long downAt, int action, int x, int y) {
        MotionEvent event = MotionEvent.obtain(downAt, SystemClock.uptimeMillis(), action, x, y, 0);
        event.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        inject(event);
    }

    private void inject(MotionEvent event) {
        try {
            if (!ui.injectInputEvent(event, true)) throw new IllegalStateException("Touch rejected");
            if (event.getActionMasked() != MotionEvent.ACTION_MOVE) discardMirror();
        } finally {
            event.recycle();
        }
    }
}
