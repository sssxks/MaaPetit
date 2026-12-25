package org.maapetit.agent;

import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Memory;
import com.sun.jna.Pointer;
import com.sun.jna.Structure;
import java.util.Arrays;
import java.nio.charset.StandardCharsets;

/** JNA consumer for desktop JVMs and Android. No Python runtime is involved. */
public final class FlowerPlan {
    public interface Agent extends Library {
        int maapetit_flower_scan_v1(Atlas atlas, Image image, double sx, double sy, int[] stacks, int capacity);
        int maapetit_flower_stock_v1(byte[] input, int length, byte[] output, int capacity);
        int maapetit_flower_touch_v1(byte[] input, int length, byte[] output, int capacity);
        int maapetit_flower_step_v1(byte[] input, int length, byte[] output, int capacity);
        int maapetit_flower_plan_v1(byte[] input, int length, byte[] output, int capacity);
    }

    private static final Agent AGENT = Native.load("petit_agent", Agent.class);

    @Structure.FieldOrder({"icons", "digits", "labels", "iconsLen", "samples"})
    public static final class Atlas extends Structure {
        public Pointer icons, digits, labels;
        public int iconsLen, samples;
    }

    @Structure.FieldOrder({"data", "length", "width", "height", "stride", "format"})
    public static final class Image extends Structure {
        public Pointer data;
        public int length, width, height, stride, format;
    }

    private static Memory copy(byte[] bytes) {
        Memory buffer = new Memory(bytes.length);
        buffer.write(0, bytes, 0, bytes.length);
        return buffer;
    }

    /** ARGB ints are BGRA bytes on arm64-v8a. Returns pairs of icon index and quantity. */
    public static int[] scan(byte[] icons, byte[] digits, byte[] labels, int[] argb, double aspect) {
        if (argb.length != 1280 * 720 || digits.length != 96L * labels.length)
            throw new IllegalArgumentException("Invalid frame or glyph lengths");
        try (Memory art = copy(icons); Memory glyphs = copy(digits); Memory values = copy(labels);
             Memory pixels = new Memory(4L * argb.length)) {
            Atlas atlas = new Atlas();
            atlas.icons = art;
            atlas.digits = glyphs;
            atlas.labels = values;
            atlas.iconsLen = icons.length;
            atlas.samples = labels.length;
            pixels.write(0, argb, 0, argb.length);
            Image image = new Image();
            image.data = pixels;
            image.width = 1280;
            image.height = 720;
            image.stride = 1280 * 4;
            image.length = argb.length * 4;
            image.format = 2;
            double ratio = aspect / (16.0 / 9.0);
            int[] output = new int[2 * 32];
            int count = AGENT.maapetit_flower_scan_v1(atlas, image, Math.min(1.0, 1.0 / ratio),
                    Math.min(1.0, ratio), output, output.length / 2);
            if (count < 0 || count > output.length / 2)
                throw new IllegalArgumentException("Invalid inventory frame");
            return Arrays.copyOf(output, count * 2);
        }
    }

    private interface Call {
        int invoke(byte[] request, int length, byte[] output, int capacity);
    }

    public static String prepare(String request) {
        return call(AGENT::maapetit_flower_plan_v1, request);
    }

    public static String step(String request) {
        return call(AGENT::maapetit_flower_step_v1, request);
    }

    public static String stock(String request) {
        return call(AGENT::maapetit_flower_stock_v1, request);
    }

    public static String touch(String request) {
        return call(AGENT::maapetit_flower_touch_v1, request);
    }

    private static String call(Call function, String request) {
        byte[] input = request.getBytes(StandardCharsets.UTF_8);
        byte[] output = new byte[4096];
        int size = function.invoke(input, input.length, output, output.length);
        if (size <= 0) throw new IllegalArgumentException("Invalid flower request buffer");
        if (size > output.length) {
            output = new byte[size];
            if (function.invoke(input, input.length, output, size) != size)
                throw new IllegalStateException("Inconsistent flower plan size");
        }
        return new String(output, 0, size, StandardCharsets.UTF_8);
    }

    public static void main(String[] args) {
        String layout = "\"rows\":1,\"cols\":3,\"cells\":[\"白百合\",null,\"青百合\"],\"obstacles\":[]";
        String params = layout + ",\"track\":true,\"resume\":true,\"reserve\":{\"青百合\":2}";
        String request = "{\"names\":[\"白百合\",\"青百合\"],\"params\":{" + params
                + "},\"inventory\":[[\"青百合\",true,3]],\"page\":[[\"白百合\",7],[\"青百合\",3]]"
                + ",\"saved\":{\"layout\":{" + layout + "},\"confirmed\":[0],\"pending\":null}}";
        System.out.println(prepare(request));
        System.out.println(step("{\"before\":3,\"events\":[\"unreadable\",\"recalled\"]}"));
        System.out.println(step("{\"before\":3,\"events\":[\"released\",{\"tile\":\"changed\",\"stack\":2}]}"));
        System.out.println(prepare(request.replace("\"pending\":null", "\"pending\":2")));
    }
}
