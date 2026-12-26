package org.maapetit.agent;

import android.graphics.Bitmap;
import android.view.MotionEvent;

/** A single clock and touch lifetime for both recorded and live games. */
abstract class CastSession implements AutoCloseable {
    private final int[] rodButton = CoastalCore.rodButton();
    private long downAt, changedAt;
    private int x, y;
    private boolean held;

    private Bitmap current;

    /** Borrow until the next capture. A streaming source can refill the same bitmap. */
    final Bitmap frame() {
        Bitmap next = capture();
        if (current != null && current != next) current.recycle();
        current = next;
        return current;
    }

    void read(CoastalCore core) { core.read(frame()); }

    abstract Bitmap capture();
    abstract long now();
    abstract void delay(long millis);
    abstract void requireGame();
    void swipe(int x, int y, int endX, int endY, int duration, int hold) {
        throw new UnsupportedOperationException("A cast recording has no navigation input");
    }
    void move(int x, int y, int endX, int endY, int leaseMs) {
        throw new UnsupportedOperationException("No navigation input");
    }
    void pan(int stickX, int stickY, int panX, int panY, int leaseMs) {
        throw new UnsupportedOperationException("No camera input");
    }
    void beforeCast(CoastalCore core) {}
    abstract void emit(long down, int action, int x, int y);

    boolean held() { return held; }
    long changedAt() { return changedAt; }
    long downAt() { return downAt; }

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
        int[] point = CoastalCore.drag(x, y, scene);
        if (point != null) dragTo(point[0], point[1]);
    }

    void dragTo(int toX, int toY) {
        if (!held) throw new IllegalStateException("Drag without touch");
        if (x == toX && y == toY) return;
        requireGame();
        x = toX;
        y = toY;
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
        try {
            if (held) send(MotionEvent.ACTION_CANCEL);
        } finally {
            held = false;
            if (current != null) current.recycle();
        }
    }
}
