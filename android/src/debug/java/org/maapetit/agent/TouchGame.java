package org.maapetit.agent;

import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.MotionEvent;
import android.view.accessibility.AccessibilityNodeInfo;

/** Calibrated for the default 2400x1080 landscape HUD. */
final class TouchGame implements AutoCloseable {
    private final UiAutomation ui;
    private long downAt, changedAt;
    private int x, y;
    private boolean held;

    TouchGame(UiAutomation ui) { this.ui = ui; }

    void requireGame() {
        AccessibilityNodeInfo root = ui.getRootInActiveWindow();
        if (root == null || !"com.HoYoverse.Planet".equals(String.valueOf(root.getPackageName()))) {
            throw new IllegalStateException("Open the game in the foreground");
        }
    }

    Bitmap frame() {
        requireGame();
        Bitmap image = ui.takeScreenshot();
        if (image == null) throw new IllegalStateException("No screen capture");
        try {
            if (image.getWidth() != 2400 || image.getHeight() != 1080) {
                throw new IllegalStateException("Expected 2400x1080 landscape");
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
        x = 2135;
        y = 790;
        downAt = SystemClock.uptimeMillis();
        held = true;
        send(MotionEvent.ACTION_DOWN);
    }

    void adjust(double dx, double dy) {
        if (!held) throw new IllegalStateException("Drag without touch");
        requireGame();
        x = Math.max(1910, Math.min(2350, (int) Math.round(x + dx * .59)));
        y = Math.max(530, Math.min(971, (int) Math.round(y + dy * .61)));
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
