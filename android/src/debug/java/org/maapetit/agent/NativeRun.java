package org.maapetit.agent;

import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.nio.charset.StandardCharsets;
import org.json.JSONObject;

/** One exclusive owner of the Rust task. Buffers live only through each JNA call. */
final class NativeRun implements AutoCloseable {
    enum Request { SCAN, AIM, BITE, REEL, EVIDENCE, DONE }
    enum Action { NONE, EAT, RETRACT, OPEN_TOOLS, SELECT_ROD, CONFIRM_CATCH, LOOK_DOWN }
    enum Input { DELAY, SWIPE, AIM, ADJUST, RELEASE, HOLD, REST, STOP, MOVE, PAN;

        boolean moving() { return this == MOVE || this == PAN; }
    }
    interface Agent extends Library {
        Pointer maapetit_run_island_v1();
        Pointer maapetit_run_timed_island_v1(long now, int seconds);
        Pointer maapetit_run_new_v1(int patrol, long now);
        int maapetit_run_validate_patrol_v2(int casts, int seconds, int meals);
        Pointer maapetit_run_survey_v1(long now, int seconds);
        Pointer maapetit_run_patrol_v3(long now, int casts, int seconds, int meals);
        void maapetit_run_interrupt_v1(Pointer p);
        void maapetit_run_free_v1(Pointer p);
        int maapetit_run_request_v1(Pointer p);
        int maapetit_run_frame_v2(Pointer p, long now, int flags, int held, long since,
                int[] image, int bytes, byte[] mask, int len, float[] fish, int count, int[] out);
        int maapetit_run_aim_v1(Pointer p, long now, long since, long age, int flags, double rx,
                double ry, double[] centers, int count, int[] out);
        int maapetit_run_bite_hud_v3(Pointer p, int[] image, int bytes, long elapsed, int[] sample);
        int maapetit_run_bobber_anchor_v1(Pointer p, int[] anchor);
        int maapetit_run_bobber_rest_v1(Pointer p, double[] center);
        int maapetit_run_landed_v1(Pointer p, long now, byte[] name, int len, int[] out);
        int maapetit_run_search_profile_v1(Pointer p, byte[] output, int capacity);
        int maapetit_run_search_sample_v1(Pointer p, int[] output, int capacity);
        int maapetit_run_result_v1(Pointer p, byte[] output, int capacity);
    }
    private static final Agent API = Native.load("petit_agent", Agent.class);
    private final int[] out = new int[10];
    private final int[] sample = new int[8];
    private Pointer handle;

    sealed interface Route permits Island, Patrol, Survey {
        Pointer start(long now);
    }

    record Island(int seconds) implements Route {
        @Override public Pointer start(long now) {
            return seconds == 0 ? API.maapetit_run_island_v1()
                    : API.maapetit_run_timed_island_v1(now, seconds);
        }
    }

    record Survey(int seconds) implements Route {
        @Override public Pointer start(long now) { return API.maapetit_run_survey_v1(now, seconds); }
    }

    record Patrol(int casts, int seconds, int meals) implements Route {
        @Override public Pointer start(long now) { return API.maapetit_run_patrol_v3(now, casts, seconds, meals); }

        Patrol {
            if (API.maapetit_run_validate_patrol_v2(casts, seconds, meals) != 0)
                throw new IllegalArgumentException("Invalid patrol limits: casts=" + casts + ", seconds=" + seconds + ", meals=" + meals);
        }
    }

    NativeRun(Route patrol, long now) {
        handle = patrol == null ? API.maapetit_run_new_v1(0, now) : patrol.start(now);
        if (handle == null) throw new IllegalStateException("无法创建任务");
    }

    Request request() {
        int request = API.maapetit_run_request_v1(handle);
        if (request < 0) throw new IllegalStateException("Invalid request");
        return Request.values()[request];
    }

    Input frame(CastSession game, int flags, int[] image, byte[] mask, CoastalModels.Detection detection) {
        int count = mask == null ? 0 : detection.fish().size();
        float[] centers = count == 0 ? null : new float[2*count];
        for (int i = 0; i < count; i++) {
            var fish = detection.fish().get(i);
            centers[2*i] = (float)fish.cx();
            centers[2*i+1] = (float)fish.cy();
        }
        long now = game.now();
        int status = API.maapetit_run_frame_v2(handle, now, flags, game.held() ? 1 : 0, now-game.changedAt(),
                image, image == null ? 0 : image.length*4, mask, mask == null ? 0 : mask.length, centers, count, out);
        return input(status);
    }

    Input aim(CastSession game, long age, int flags, CoastalModels.Detection scene) {
        out[8] = out[9] = 0;
        var ring = scene.reticle();
        long now = game.now();
        return input(API.maapetit_run_aim_v1(handle, now, now - game.changedAt(), age, flags,
                ring == null ? 0 : ring.cx(), ring == null ? 0 : ring.cy(),
                scene.fish().isEmpty() ? null : CoastalCore.centers(scene), scene.fish().size(), out));
    }

    int biteHud(int[] image, long elapsed, PatrolTrace trace) {
        int flags = API.maapetit_run_bite_hud_v3(handle, image, image.length * 4, elapsed, sample);
        if (flags < 0) throw new IllegalStateException("Bite HUD detection failed");
        if (trace != null) trace.bite(elapsed, image, sample, (flags & CoastalCore.BITE) != 0);
        return flags;
    }

    boolean bobberAnchor(int[] anchor) {
        return API.maapetit_run_bobber_anchor_v1(handle, anchor) == 1;
    }

    int shadowProbe() { return sample[7]; }

    boolean missingDip() { return sample[0] <= 0; }
    int firstDipMs() { return sample[0]; }

    String contact(long waitMs, boolean hooked) {
        double[] center = new double[2];
        int found = API.maapetit_run_bobber_rest_v1(handle, center);
        if (found < 0) throw new IllegalStateException("Bobber position unavailable");
        return "firstDipMs=" + sample[0] + " waitMs=" + waitMs + " hooked=" + hooked
                + (found == 1 ? " floatX=" + center[0] + " floatY=" + center[1] : "");
    }

    Input evidence(long now, String name) {
        out[8] = out[9] = 0;
        byte[] fish = name == null ? null : name.getBytes(StandardCharsets.UTF_8);
        return input(API.maapetit_run_landed_v1(handle, now, fish, fish == null ? 0 : fish.length, out));
    }

    private Input input(int status) {
        if (status != 0) throw new IllegalStateException("Invalid coastal observation");
        return Input.values()[out[0]];
    }

    boolean tracking() { return out[0] == Input.MOVE.ordinal() && out[7] == 1; }
    Action action() { return Action.values()[out[8]]; }
    boolean lostShadow() { return out[9] != 0; }

    String motion(Input input) {
        if (input == Input.ADJUST && out[2] != 0) return " dragTo=" + out[2] + "," + out[3];
        if (input == Input.PAN) return " stick=" + out[2] + "," + out[3] + " camera=" + out[4] + "," + out[5];
        return input == Input.MOVE || input == Input.SWIPE
                ? " delta=" + (out[4] - out[2]) + "," + (out[5] - out[3]) + " settleMs=" + out[1]
                : "";
    }

    void dispatch(Input input, CastSession game, CoastalModels.Detection scene) {
        switch (input) {
            case PAN -> game.pan(out[2], out[3], out[4], out[5], out[6]);
            case MOVE -> game.move(out[2], out[3], out[4], out[5], out[6]);
            case SWIPE -> game.swipe(out[2], out[3], out[4], out[5], out[6], out[7]);
            case AIM -> game.hold();
            case ADJUST -> {
                if (out[2] != 0) game.dragTo(out[2], out[3]);
                else game.adjust(scene);
            }
            case RELEASE, REST, STOP -> game.release();
            case HOLD -> game.hold();
            case DELAY -> {}
        }
        if (out[1] > 0) game.delay(out[1]);
    }

    // JSON counters gain digits during a long patrol. Keep the high-water
    // capacity and never let a failed diagnostic abort an active cast.
    private byte[] profile;

    int searchSample(int[] output) {
        return API.maapetit_run_search_sample_v1(handle, output, output.length);
    }

    String searchReport() {
        if (profile == null) profile = new byte[1024];
        while (true) {
            int size = API.maapetit_run_search_profile_v1(handle, profile, profile.length);
            if (size >= 0) return "search=" + new String(profile, 0, size, StandardCharsets.UTF_8);
            if (profile.length >= 16384) return "searchUnavailable=true";
            profile = new byte[profile.length * 2];
        }
    }

    void interrupt() { API.maapetit_run_interrupt_v1(handle); }

    Result result() throws Exception {
        if (request() != Request.DONE) throw new IllegalStateException("Missing task result");
        byte[] json = new byte[8192];
        int n = API.maapetit_run_result_v1(handle, json, json.length);
        while (n < 0 && json.length < 16 * 1024 * 1024) {
            json = new byte[json.length * 2];
            n = API.maapetit_run_result_v1(handle, json, json.length);
        }
        if (n < 0) throw new IllegalStateException("Missing task result");
        var result = new JSONObject(new String(json, 0, n, StandardCharsets.UTF_8));
        var fish = result.getJSONArray("catches");
        var catches = new java.util.ArrayList<String>(fish.length());
        for (int i = 0; i < fish.length(); i++) catches.add(fish.getString(i));
        return new Result(result.getString("reason"), result.getInt("attempts"),
                result.getInt("bites"), result.getInt("meal_requests"), catches);
    }

    record Result(String reason, int attempts, int bites, int meals, java.util.List<String> catches) {
        String display(boolean patrol) {
            String message = switch (reason) {
                case "complete" -> "完成巡逻";
                case "interrupted" -> "游戏已离开前台，已停止";
                case "deadline" -> "已到时间";
                case "lost" -> "未找到海岸";
                case "blocked" -> "通行受阻";
                case "exhausted" -> "体力不足，请检查快捷食物";
                case "not_ready" -> "无法确认鱼竿，请检查右侧工具栏";
                case "no_fish" -> "未发现鱼影";
                case "no_bite" -> "未等到咬钩，请检查鱼竿";
                case "cancelled" -> "鱼竿已收回，未等到咬钩";
                default -> "收线超时，请检查鱼竿";
            };
            if (!patrol) {
                if (!reason.equals("complete")) return message;
                return catches.isEmpty() ? "已提竿，渔获待确认" : "钓到" + catches.get(0);
            }
            var counts = new java.util.LinkedHashMap<String, Integer>();
            for (String fish : catches) counts.merge(fish, 1, Integer::sum);
            var names = new java.util.ArrayList<String>();
            counts.forEach((name, count) -> names.add(count == 1 ? name : name + " × " + count));
            return message + "\n抛竿 " + attempts + " 次　咬钩 " + bites
                    + " 次　钓获 " + catches.size() + " 条" + (meals == 0 ? "" : "　补给 " + meals + " 次")
                    + (names.isEmpty() ? "" : "\n" + String.join("、", names));
        }
    }

    @Override public void close() {
        API.maapetit_run_free_v1(handle);
        handle = null;
    }
}
