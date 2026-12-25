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

    @Override void beforeCast(CoastalCore core) {
        // A cold model invocation can outlive the frame that authorized aiming.
        Bitmap fresh = frame();
        try {
            if ((core.observe(fresh) & CoastalCore.READY) == 0) {
                throw new IllegalStateException("抛竿前鱼竿状态已变化");
            }
        } finally {
            fresh.recycle();
        }
    }

    @Override Bitmap frame() {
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

    @Override long now() { return SystemClock.uptimeMillis(); }
    @Override void delay(long millis) { SystemClock.sleep(millis); }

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
        try {
            if (!ui.injectInputEvent(event, true)) throw new IllegalStateException("Touch rejected");
        } finally {
            event.recycle();
        }
    }
}
