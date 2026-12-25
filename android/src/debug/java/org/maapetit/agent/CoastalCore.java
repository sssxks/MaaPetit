package org.maapetit.agent;

import android.graphics.Bitmap;
import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.nio.ByteOrder;

/** Ownership and pixel layout for petit_agent.h. One instance per cast. */
final class CoastalCore implements AutoCloseable {
    interface Agent extends Library {
        int maapetit_coastal_observe_v1(int[] bgra, int length);
        int maapetit_coastal_view_v1(int[] bgra, int length, int[] view, int capacity);
        int maapetit_coastal_drag_v1(int[] point, double rx, double ry, double[] fish, int count);
        int maapetit_coastal_input_v1(int[] view, int bytes, int cx, int cy, Pointer out, int count);
        Pointer maapetit_cast_new_v1();
        int maapetit_cast_step_v1(Pointer cast, long now, int flags, int held, long sinceInput);
        void maapetit_cast_free_v1(Pointer cast);
    }

    static final int READY = 1, BITE = 2, REEL = 4, RED = 8, FISH = 16, HIT = 32;
    enum Action {
        AIM, ADJUST, RELEASE, WAIT, HOLD, REST,
        NOT_READY, NO_FISH, NO_BITE, NO_REEL, FINISHED, TIMEOUT
    }
    private static final Agent AGENT = Native.load("petit_agent", Agent.class);
    private final int[] pixels = new int[1280 * 576];
    private Pointer cast = AGENT.maapetit_cast_new_v1();

    int observe(Bitmap frame) {
        if (frame.getWidth() != 1280 || frame.getHeight() != 576 ||
                ByteOrder.nativeOrder() != ByteOrder.LITTLE_ENDIAN) {
            throw new IllegalArgumentException("Expected 1280x576 little-endian ARGB pixels");
        }
        frame.getPixels(pixels, 0, 1280, 0, 0, 1280, 576);
        int flags = AGENT.maapetit_coastal_observe_v1(pixels, pixels.length * 4);
        if (flags < 0) throw new IllegalStateException("HUD detection failed");
        return flags;
    }

    /** Normalize the same frame most recently passed to observe(). */
    void desktopView(int[] output) {
        if (AGENT.maapetit_coastal_view_v1(pixels, pixels.length * 4, output, output.length * 4) != 0) {
            throw new IllegalStateException("Invalid frame size");
        }
    }

    static void fillTensor(int[] pixels, int cx, int cy, java.nio.FloatBuffer input) {
        input.clear();
        int code = AGENT.maapetit_coastal_input_v1(pixels, pixels.length * 4,
                cx, cy, Native.getDirectBufferPointer(input), input.capacity());
        if (code != 0) throw new IllegalArgumentException("Invalid model input shape");
    }

    static int[] drag(int x, int y, CoastalModels.Detection scene) {
        var ring = scene.reticle();
        if (ring == null || scene.fish().isEmpty()) return null;
        int[] point = {x, y};
        double[] centers = new double[scene.fish().size() * 2];
        int i = 0;
        for (var fish : scene.fish()) {
            centers[i++] = fish.cx();
            centers[i++] = fish.cy();
        }
        int accepted = AGENT.maapetit_coastal_drag_v1(point, ring.cx(), ring.cy(),
                centers, scene.fish().size());
        if (accepted < 0) throw new IllegalStateException("Invalid fish coordinates");
        return accepted == 1 ? point : null;
    }

    Action step(long now, int flags, boolean held, long sinceInput) {
        int code = AGENT.maapetit_cast_step_v1(cast, now, flags, held ? 1 : 0, sinceInput);
        if (code < 0) throw new IllegalStateException("Invalid cast observation");
        return Action.values()[code];
    }

    @Override public void close() {
        AGENT.maapetit_cast_free_v1(cast);
        cast = null;
    }
}
