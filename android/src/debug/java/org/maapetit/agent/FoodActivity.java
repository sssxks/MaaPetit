package org.maapetit.agent;

import android.app.Activity;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.os.RemoteException;
import android.webkit.JavascriptInterface;
import android.webkit.WebView;
import android.widget.Toast;
import org.json.JSONException;
import rikka.shizuku.Shizuku;

public final class FoodActivity extends Activity {
    private FoodStore store;
    private WebView page;
    private boolean starting;

    public final class Bridge {
        @JavascriptInterface public String state() {
            try {
                return store.state().toString();
            } catch (JSONException error) {
                return "{}";
            }
        }

        @JavascriptInterface public void back() { runOnUiThread(FoodActivity.this::finish); }
        @JavascriptInterface public void scan() { runOnUiThread(() -> begin(null)); }
        @JavascriptInterface public void select(String plan) { runOnUiThread(() -> begin(plan)); }
    }

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        store = new FoodStore(this);
        page = LocalPage.open(this, view -> view.addJavascriptInterface(new Bridge(), "Glenn"),
                "food.html", "food.css", "dishPlan.js", "food.js");
    }

    private void begin(String plan) {
        if (starting || isDestroyed() || !hasWindowFocus()) return;
        if (!Shizuku.pingBinder() || Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED) {
            Toast.makeText(this, R.string.food_authorize, Toast.LENGTH_LONG).show();
            return;
        }
        try {
            starting = true;
            store.prepare(plan);
            (plan == null ? GameTask.FOOD_SCAN : GameTask.FOOD_SELECT).launch(this);
        } catch (RemoteException | JSONException | RuntimeException error) {
            starting = false;
            Toast.makeText(this, R.string.launch_failed, Toast.LENGTH_LONG).show();
        }
    }

    @Override protected void onDestroy() {
        page.removeJavascriptInterface("Glenn");
        LocalPage.destroy(page);
        super.onDestroy();
    }
}
