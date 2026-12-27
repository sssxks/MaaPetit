package org.maapetit.agent;

import android.graphics.Bitmap;
import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.nio.ByteOrder;
import java.nio.IntBuffer;

/** Ownership and pixel layout for petit_agent.h. Shared frame storage. */
final class CoastalCore {
    interface Agent extends Library {
        void maapetit_rod_button_v1(int[] point);
        int maapetit_coastal_rgba_v1(Pointer plane, int length, int[] bgra, int capacity);
        int maapetit_coastal_observe_v2(int[] bgra, int length);
        int maapetit_coastal_gear_hud_v1(int[] bgra, int length, int scan);
        int maapetit_coastal_view_v1(int[] bgra, int length, IntBuffer view, int capacity);
        int maapetit_coastal_aligned_v2(double rx, double ry, double[] fish, int count);
        int maapetit_coastal_drag_v1(int[] point, double rx, double ry, double[] fish, int count);
        int maapetit_coastal_input_v1(IntBuffer view, int bytes, int cx, int cy, Pointer out, int count);
        Pointer maapetit_reticle_new_v1(byte[] miss, byte[] hit, int size);
        int maapetit_reticle_candidates_v1(Pointer detector, IntBuffer pixels, int bytes, double[] out, int count);
        void maapetit_reticle_free_v1(Pointer detector);
    }

    static final int READY = 1, BITE = 2, REEL = 4, RED = 8, FISH = 16, HIT = 32, RETICLE = 128;
    private static final Agent AGENT = Native.load("petit_agent", Agent.class);
    private final int[] pixels = new int[1280 * 576];
    int[] pixels() { return pixels; }

    int observe(Bitmap frame) {
        read(frame);
        return hud();
    }

    void read(Bitmap frame) {
        if (frame.getWidth() != 1280 || frame.getHeight() != 576 ||
                ByteOrder.nativeOrder() != ByteOrder.LITTLE_ENDIAN) {
            throw new IllegalArgumentException("Expected 1280x576 little-endian ARGB pixels");
        }
        frame.getPixels(pixels, 0, 1280, 0, 0, 1280, 576);
    }

    boolean readOpaque(java.nio.ByteBuffer plane) {
        if (!plane.isDirect() || ByteOrder.nativeOrder() != ByteOrder.LITTLE_ENDIAN) return false;
        int size = pixels.length * Integer.BYTES;
        if (plane.remaining() < size) return false;
        return AGENT.maapetit_coastal_rgba_v1(Native.getDirectBufferPointer(plane.slice()),
                size, pixels, size) == 0;
    }

    int gearHud(boolean scan) {
        return checked(AGENT.maapetit_coastal_gear_hud_v1(pixels, pixels.length * 4, scan ? 1 : 0));
    }

    int hud() {
        return checked(AGENT.maapetit_coastal_observe_v2(pixels, pixels.length * 4));
    }

    private static int checked(int flags) {
        if (flags < 0) throw new IllegalStateException("HUD detection failed");
        return flags;
    }

    /** Normalize the same frame most recently passed to observe(). */
    void desktopView(IntBuffer output) {
        if (AGENT.maapetit_coastal_view_v1(pixels, pixels.length * 4, output, output.capacity() * 4) != 0) {
            throw new IllegalStateException("Invalid frame size");
        }
    }

    static void fillTensor(IntBuffer pixels, int cx, int cy, java.nio.FloatBuffer input) {
        input.clear();
        int code = AGENT.maapetit_coastal_input_v1(pixels, pixels.capacity() * 4,
                cx, cy, Native.getDirectBufferPointer(input), input.capacity());
        if (code != 0) throw new IllegalArgumentException("Invalid model input shape");
    }

    static int[] rodButton() {
        int[] point = new int[2];
        AGENT.maapetit_rod_button_v1(point);
        return point;
    }

    static double[] centers(CoastalModels.Detection scene) {
        double[] centers = new double[scene.fish().size() * 2];
        int i = 0;
        for (var fish : scene.fish()) {
            centers[i++] = fish.cx();
            centers[i++] = fish.cy();
        }
        return centers;
    }

    static boolean aligned(CoastalModels.Detection scene) {
        var ring = scene.reticle();
        if (ring == null || ring.state() != CoastalModels.State.HIT) return false;
        double[] boxes = new double[scene.fish().size() * 4];
        int i = 0;
        for (var fish : scene.fish()) {
            boxes[i++] = fish.cx();
            boxes[i++] = fish.cy();
            boxes[i++] = fish.w();
            boxes[i++] = fish.h();
        }
        int result = AGENT.maapetit_coastal_aligned_v2(ring.cx(), ring.cy(),
                boxes.length == 0 ? null : boxes, scene.fish().size());
        if (result < 0) throw new IllegalStateException("Invalid fish coordinates");
        return result == 1;
    }

    static int[] drag(int x, int y, CoastalModels.Detection scene) {
        var ring = scene.reticle();
        if (ring == null || scene.fish().isEmpty()) return null;
        int[] point = {x, y};
        int accepted = AGENT.maapetit_coastal_drag_v1(point, ring.cx(), ring.cy(),
                centers(scene), scene.fish().size());
        if (accepted < 0) throw new IllegalStateException("Invalid fish coordinates");
        return accepted == 1 ? point : null;
    }

    static final class Finder implements AutoCloseable {
        private Pointer handle;
        private double[] proposals = new double[4 * 8];

        Finder(byte[] miss, byte[] hit) {
            if (miss.length != hit.length) throw new IllegalArgumentException("Mismatched templates");
            handle = AGENT.maapetit_reticle_new_v1(miss, hit, miss.length);
            if (handle == null) throw new IllegalArgumentException("Invalid reticle templates");
        }

        int find(IntBuffer pixels) {
            while (true) {
                int count = AGENT.maapetit_reticle_candidates_v1(handle, pixels, pixels.capacity() * 4,
                        proposals, proposals.length / 4);
                if (count < 0) throw new IllegalStateException("Reticle detection failed");
                if (count <= proposals.length / 4) return count;
                proposals = new double[count * 4];
            }
        }

        int x(int index) { return (int) proposals[4 * index]; }
        int y(int index) { return (int) proposals[4 * index + 1]; }
        double score(int index) { return proposals[4 * index + 2]; }
        int state(int index) { return (int) proposals[4 * index + 3]; }

        @Override public void close() {
            AGENT.maapetit_reticle_free_v1(handle);
            handle = null;
        }
    }
}
