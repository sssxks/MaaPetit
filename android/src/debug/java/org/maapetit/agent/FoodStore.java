package org.maapetit.agent;

import android.content.Context;
import android.content.SharedPreferences;
import java.time.Instant;
import java.util.UUID;
import org.json.JSONException;
import org.json.JSONObject;

/** Session handoff across the process restart caused by am instrument. */
final class FoodStore {
    private final SharedPreferences prefs;

    FoodStore(Context context) {
        prefs = context.getSharedPreferences("glenn", Context.MODE_PRIVATE);
    }

    private static void save(SharedPreferences.Editor editor) {
        if (!editor.commit()) throw new IllegalStateException("未能保存料理记录");
    }

    JSONObject state() throws JSONException {
        JSONObject state = new JSONObject().put("message", prefs.getString("last", ""));
        String data = prefs.getString("inventory", null);
        if (data != null) {
            JSONObject inventory = new JSONObject(data);
            inventory.remove("account");
            state.put("inventory", inventory);
        }
        return state;
    }

    void prepare(String plan) throws JSONException {
        var edit = prefs.edit().remove("plan").putString("last", "任务中断，请检查游戏中的待售列表");
        if (plan != null) {
            var request = new JSONObject(plan);
            var inventory = new JSONObject(prefs.getString("inventory", "{}"));
            if (!inventory.getString("scan").equals(request.getString("scan")))
                throw new IllegalStateException("扫描记录已更新，请重新选择");
            save(edit.putString("plan", request.toString()));
        } else {
            // Only replace a finished inventory after the next successful
            // scan. Leaving the store while switching apps can abort startup.
            save(edit);
        }
    }

    JSONObject request(String mode, String rehearsal) throws JSONException {
        JSONObject input = new JSONObject();
        if ("food-scan".equals(mode)) {
            prepare(null);
            return input.put("action", "scan");
        }
        String plan = rehearsal != null ? rehearsal : prefs.getString("plan", null);
        save(prefs.edit().remove("plan"));
        if (plan == null) throw new IllegalStateException("请先选择待售料理");
        var details = new JSONObject(plan);
        var inventory = new JSONObject(prefs.getString("inventory", "{}"));
        if (rehearsal == null && !inventory.getString("scan").equals(details.getString("scan")))
            throw new IllegalStateException("请重新扫描料理");
        return input.put("action", rehearsal == null ? "select" : "rehearse")
                .put("selection", new JSONObject().put("inventory", inventory)
                        .put("sell", details.getJSONObject("sell")).put("reserve", details.getLong("reserve")));
    }

    void failure(String message) {
        save(prefs.edit().remove("plan").putString("last", message));
    }

    String finish(String mode, JSONObject data) throws JSONException {
        var edit = prefs.edit();
        String status = switch (mode) {
            case "food-scan" -> {
                data.put("scan", UUID.randomUUID().toString()).put("time", Instant.now().toString());
                edit.putString("inventory", data.toString());
                yield "已识别 " + data.getJSONArray("dishes").length() + " 格料理，跳过 " + data.getInt("skipped") + " 格";
            }
            case "food-rehearse" -> "已核对并取消选择";
            default -> "已勾选，请在格连商店核对后自行出售";
        };
        save(edit.putString("last", status));
        return status;
    }
}
