import com.sun.jna.Library;
import com.sun.jna.Native;
import java.nio.charset.StandardCharsets;

/** JNA consumer for desktop JVMs and Android. No Python runtime is involved. */
public final class FlowerPlan {
    public interface Agent extends Library {
        int maapetit_flower_plan_v1(byte[] input, int length, byte[] output, int capacity);
    }

    private static final Agent AGENT = Native.load("petit_agent", Agent.class);

    public static String prepare(String request) {
        byte[] input = request.getBytes(StandardCharsets.UTF_8);
        byte[] output = new byte[4096];
        int size = AGENT.maapetit_flower_plan_v1(input, input.length, output, output.length);
        if (size <= 0) throw new IllegalArgumentException("Invalid flower request buffer");
        if (size > output.length) {
            output = new byte[size];
            if (AGENT.maapetit_flower_plan_v1(input, input.length, output, size) != size)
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
        System.out.println(prepare(request.replace("\"pending\":null", "\"pending\":2")));
    }
}
