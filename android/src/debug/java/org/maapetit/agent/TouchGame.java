package org.maapetit.agent;

import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.MotionEvent;
import android.view.accessibility.AccessibilityNodeInfo;

/** Calibrated for the default 2400x1080 landscape HUD. */
final class TouchGame implements AutoCloseable {
    static final int ROD_X = 2135, ROD_Y = 790;
    private final UiAutomation ui;
    private long downAt, changedAt;
    private int x, y;
    private boolean held;

    TouchGame(UiAutomation ui) { this.ui = ui; }

    boolean inForeground() {
        AccessibilityNodeInfo root = ui.getRootInActiveWindow();
        return root != null && "com.HoYoverse.Planet".equals(String.valueOf(root.getPackageName()));
    }

    void requireGame() {
        if (!inForeground()) throw new IllegalStateException("请将星布谷地切到前台");
    }

    Bitmap frame() {
        requireGame();
        Bitmap image = ui.takeScreenshot();
        if (image == null) throw new IllegalStateException("截图失败");
        try {
            if (image.getWidth() != 2400 || image.getHeight() != 1080) {
                throw new IllegalStateException("需要 2400×1080 横屏画面");
            }
            Bitmap small = Bitmap.createScaledBitmap(image, 1280, 576, true);
            if (small.getConfig() != Bitmap.Config.HARDWARE) return small;
            try {
                return small.copy(Bitmap.Config.ARGB_8888, false);
            } finally {
                small.recycle();
            }
        } finally {
            image.recycle();
        }
    }

    boolean held() { return held; }
    long changedAt() { return changedAt; }

    void hold() {
        if (held) return;
        requireGame();
        x = ROD_X;
        y = ROD_Y;
        downAt = SystemClock.uptimeMillis();
        held = true;
        send(MotionEvent.ACTION_DOWN);
    }

    void adjust(CoastalModels.Detection scene) {
        if (!held) throw new IllegalStateException("Drag without touch");
        int[] point = CoastalCore.drag(x, y, scene);
        if (point == null || (x == point[0] && y == point[1])) return;
        requireGame();
        x = point[0];
        y = point[1];
        send(MotionEvent.ACTION_MOVE);
    }

    void release() {
        if (!held) return;
        send(MotionEvent.ACTION_UP);
        held = false;
    }

    private void send(int action) {
        MotionEvent event = MotionEvent.obtain(downAt, SystemClock.uptimeMillis(), action, x, y, 0);
        event.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        try {
            if (!ui.injectInputEvent(event, true)) throw new IllegalStateException("Touch rejected");
            changedAt = SystemClock.uptimeMillis();
        } finally {
            event.recycle();
        }
    }

    @Override public void close() {
        if (held) send(MotionEvent.ACTION_CANCEL);
        held = false;
    }
}
