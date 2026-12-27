package org.maapetit.agent;

import java.io.IOException;
import java.nio.IntBuffer;

final class NativeFish extends NativeModel implements CoastalModels.Fish {
    NativeFish(byte[] model, int threads, String profile) throws IOException {
        super(model, FISH, threads == 0 ? 3 : threads, profile);
    }

    @Override public int detect(IntBuffer pixels, float[] boxes) {
        return API.maapetit_fish_detect_v1(handle(), pixels, pixels.capacity() * Integer.BYTES, boxes, boxes.length / 6);
    }
}
