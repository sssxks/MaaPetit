package org.maapetit.agent;

import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import ai.onnxruntime.providers.NNAPIFlags;
import android.os.Bundle;
import java.util.EnumSet;

/** Device-specific ORT settings. The task sees only the resulting observations. */
record ScanOptions(int fishThreads, int shoreThreads, boolean spin, Shore shore, boolean parallel) {
    enum Shore { AUTO, CPU, NNAPI, NNAPI_FP16 }

    static ScanOptions parse(String mode, Bundle args) {
        boolean test = "benchmark".equals(mode) || "replay".equals(mode);
        boolean patrol = "patrol".equals(mode) || "survey".equals(mode);
        int fish = test || patrol ? count(args, "threads", patrol ? 3 : 0) : 0;
        boolean spin = !test || !"no".equals(args.getString("spin"));
        Shore shore = switch (args.getString("shoreProvider", patrol ? "auto" : "cpu")) {
            case "auto" -> Shore.AUTO;
            case "cpu" -> Shore.CPU;
            case "nnapi" -> Shore.NNAPI;
            case "nnapi16" -> Shore.NNAPI_FP16;
            default -> throw new IllegalArgumentException("Expected auto, cpu, nnapi or nnapi16");
        };
        return new ScanOptions(fish, test ? count(args, "shoreThreads", 2) : 2, spin, shore,
                "yes".equals(args.getString("parallel", shore == Shore.AUTO ? "yes" : "no")));
    }

    ScanOptions withShore(Shore selected) {
        return new ScanOptions(fishThreads, shoreThreads, spin, selected, parallel && selected != Shore.CPU);
    }

    private static int count(Bundle args, String key, int fallback) {
        int n = Integer.parseInt(args.getString(key, Integer.toString(fallback)));
        if (n < 0 || n > 8) throw new IllegalArgumentException("Expected 0 to 8 threads");
        return n;
    }

    void configureCpu(OrtSession.SessionOptions options, int threads) throws OrtException {
        if (!spin) options.addConfigEntry("session.intra_op.allow_spinning", "0");
        if (threads > 0) options.setIntraOpNumThreads(threads);
    }

    void configureShore(OrtSession.SessionOptions options) throws OrtException {
        configureCpu(options, shoreThreads);
        if (shore == Shore.CPU) return;
        var flags = EnumSet.of(NNAPIFlags.CPU_DISABLED);
        if (shore == Shore.NNAPI_FP16) flags.add(NNAPIFlags.USE_FP16);
        options.addNnapi(flags);
    }
}
