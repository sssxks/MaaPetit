package org.maapetit.agent;

import android.os.Bundle;

/** Device-specific inference settings. The task sees only the resulting observations. */
record ScanOptions(int fishThreads, int shoreThreads, boolean spin, Fish fish, Shore shore, boolean parallel) {
    enum Fish { AUTO, CPU, NNAPI }
    enum Shore { AUTO, CPU, NNAPI, NNAPI_FP16 }

    static ScanOptions parse(String mode, Bundle args) {
        boolean test = "benchmark".equals(mode) || "replay".equals(mode);
        boolean patrol = "patrol".equals(mode) || "survey".equals(mode);
        int fish = test || patrol ? count(args, "threads", patrol ? 3 : 0) : 0;
        boolean spin = !test || !"no".equals(args.getString("spin"));
        Fish provider = switch (args.getString("fishProvider",patrol ? "auto" : "cpu")) {
            case "auto" -> Fish.AUTO;
            case "cpu" -> Fish.CPU;
            case "nnapi" -> Fish.NNAPI;
            default -> throw new IllegalArgumentException("Expected auto, cpu or nnapi");
        };
        Shore shore = switch (args.getString("shoreProvider", patrol ? "auto" : "cpu")) {
            case "auto" -> Shore.AUTO;
            case "cpu" -> Shore.CPU;
            case "nnapi" -> Shore.NNAPI;
            case "nnapi16" -> Shore.NNAPI_FP16;
            default -> throw new IllegalArgumentException("Expected auto, cpu, nnapi or nnapi16");
        };
        return new ScanOptions(fish, test ? count(args, "shoreThreads", 2) : 2, spin, provider, shore,
                "yes".equals(args.getString("parallel", shore == Shore.AUTO ? "yes" : "no")));
    }

    ScanOptions withShore(Shore selected) {
        return new ScanOptions(fishThreads, shoreThreads, spin, fish, selected, parallel && selected != Shore.CPU);
    }

    private static int count(Bundle args, String key, int fallback) {
        int n = Integer.parseInt(args.getString(key, Integer.toString(fallback)));
        if (n < 0 || n > 8) throw new IllegalArgumentException("Expected 0 to 8 threads");
        return n;
    }
}
