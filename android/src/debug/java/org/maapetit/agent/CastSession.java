package org.maapetit.agent;

import android.graphics.Bitmap;
import android.view.MotionEvent;

/** A single clock and touch lifetime for both recorded and live games. */
abstract class CastSession implements AutoCloseable {
    private final int[] rodButton = CoastalCore.rodButton();
    private long downAt, changedAt;
    private int x, y;
    private boolean held;

    abstract Bitmap frame();
    abstract long now();
    abstract void delay(long millis);
    abstract void requireGame();
    void swipe(int x, int y, int endX, int endY, int duration, int hold) {
        throw new UnsupportedOperationException("A cast recording has no navigation input");
    }
    void move(int x, int y, int endX, int endY, int leaseMs) {
        throw new UnsupportedOperationException("No navigation input");
    }
    void stopMoving() {}
    void beforeCast(CoastalCore core) {}
    abstract void emit(long down, int action, int x, int y);

    boolean held() { return held; }
    long changedAt() { return changedAt; }

    void hold() {
        if (held) return;
        requireGame();
        x = rodButton[0];
        y = rodButton[1];
        downAt = now();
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
        requireGame();
        send(MotionEvent.ACTION_UP);
        held = false;
    }

    private void send(int action) {
        emit(downAt, action, x, y);
        changedAt = now();
    }

    @Override public void close() {
        if (held) send(MotionEvent.ACTION_CANCEL);
        held = false;
    }
}
