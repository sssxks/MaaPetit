package org.maapetit.agent;

import java.io.IOException;
import java.nio.IntBuffer;

final class NativeFish extends NativeModel implements CoastalModels.Fish {
    static NativeFish open(byte[] model, ScanOptions.Fish provider, int threads, String profile)
            throws IOException {
        if (provider == ScanOptions.Fish.NNAPI) return new NativeFish(model, FISH_NNAPI, threads, profile);
        if (provider == ScanOptions.Fish.AUTO && android.os.Build.VERSION.SDK_INT >= 30) {
            try {
                return new NativeFish(model, FISH_NNAPI, threads, profile);
            } catch (IOException unavailable) {
                android.util.Log.w("MaaPetit", "Fish NNAPI unavailable, using CPU", unavailable);
            }
        }
        return new NativeFish(model, FISH, threads, profile);
    }

    private NativeFish(byte[] model, int kind, int threads, String profile) throws IOException {
        super(model, kind, threads == 0 ? 3 : threads, profile);
    }

    @Override public String provider() {
        return API.maapetit_model_accelerated_v1(handle()) != 0 ? "PETIT_NNAPI" : "PETIT_CPU";
    }

    @Override public int detect(IntBuffer pixels, float[] boxes) {
        return API.maapetit_fish_detect_v1(handle(), pixels, pixels.capacity() * Integer.BYTES, boxes, boxes.length / 6);
    }
}
