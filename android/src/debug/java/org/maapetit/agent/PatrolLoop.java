package org.maapetit.agent;

import java.util.ArrayList;
import java.util.function.Consumer;

/** One bounded field run. Only game observations and actions cross this boundary. */
final class PatrolLoop {
    enum Action { OBSERVE, WALK, SHORT_WALK, FACE_SEA, CAST, LOST_COAST, BLOCKED, NOT_READY }
    record Order(Action action, float x, float y) {}
    record Shore(float x, float y, float distance, boolean pier) {}
    record Target(float x, float y) {}
    record Scene(boolean ready, Shore shore, Target target, boolean stalled) {}
    record Result(String status, String fish, boolean resume) {}

    interface Coast {
        long now();
        Scene scan() throws Exception;
        void settle();
        void walk(float x, float y, boolean brief);
        void turn(float degrees);
        Result cast() throws Exception;
    }
    interface Planner { Order next(Scene scene); }

    static String run(Coast coast, Planner planner, Consumer<String> log) throws Exception {
        long start = coast.now();
        int casts = 0;
        var fish = new ArrayList<String>();
        String reason = "已到时间";
        patrol:
        while (coast.now() - start < 180000) {
            Scene scene = coast.scan();
            Order order = planner.next(scene);
            log.accept((coast.now() - start) + "ms " + order + " " + scene);
            if (coast.now() - start >= 180000) break;
            switch (order.action()) {
                case OBSERVE -> coast.settle();
                case WALK, SHORT_WALK -> coast.walk(order.x(), order.y(), order.action() == Action.SHORT_WALK);
                case FACE_SEA -> coast.turn(order.x());
                case LOST_COAST -> { reason = "未找到海岸"; break patrol; }
                case BLOCKED -> { reason = "通行受阻"; break patrol; }
                case NOT_READY -> { reason = "鱼竿未就绪"; break patrol; }
                case CAST -> {
                    Result result = coast.cast();
                    casts++;
                    log.accept("第" + casts + "竿 " + result.status());
                    if (result.fish() != null) fish.add(result.fish());
                    if (!result.resume()) { reason = result.status(); break patrol; }
                    if (casts >= 3) { reason = "完成巡逻"; break patrol; }
                    coast.settle();
                }
            }
        }
        return reason + "，尝试 " + casts + " 竿，确认 " + fish.size() + " 条" +
                (fish.isEmpty() ? "" : "（" + String.join("、", fish) + "）");
    }
}
