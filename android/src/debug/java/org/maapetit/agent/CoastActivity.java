package org.maapetit.agent;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.os.RemoteException;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;
import android.widget.PopupMenu;
import java.text.DateFormat;
import java.util.Date;
import rikka.shizuku.Shizuku;

public final class CoastActivity extends Activity {
    private TextView state;
    private Button connect;
    private View actions;

    private static int lastLabel(SharedPreferences prefs) {
        String saved = prefs.getString("mode", null);
        if (saved == null) return prefs.getBoolean("cast", false) ? R.string.last_cast : R.string.last_probe;
        return switch (saved) {
            case "probe" -> R.string.last_probe;
            case "cast" -> R.string.last_cast;
            case "patrol" -> R.string.last_patrol;
            default -> R.string.last_unknown;
        };
    }

    private final Shizuku.OnBinderReceivedListener connected = this::refresh;
    private final Shizuku.OnBinderDeadListener disconnected = this::refresh;
    private final Shizuku.OnRequestPermissionResultListener permission = (code, grant) -> refresh();

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.coast);
        state = findViewById(R.id.state);
        actions = findViewById(R.id.actions);
        connect = findViewById(R.id.connect);

        findViewById(R.id.more).setOnClickListener(this::showTools);
        connect.setOnClickListener(v -> {
            if (!Shizuku.pingBinder()) {
                showStatus(R.string.start_service);
            } else if (Shizuku.shouldShowRequestPermissionRationale()) {
                showStatus(R.string.allow_service);
            } else {
                Shizuku.requestPermission(1);
            }
        });
        findViewById(R.id.patrol).setOnClickListener(v -> begin(GameTask.PATROL));
        Shizuku.addBinderReceivedListenerSticky(connected);
        Shizuku.addBinderDeadListener(disconnected);
        Shizuku.addRequestPermissionResultListener(permission);
    }

    @Override protected void onResume() {
        super.onResume();
        refresh();
    }

    private void showTools(View anchor) {
        var menu = new PopupMenu(this, anchor);
        if (actions.getVisibility() == View.VISIBLE) {
            menu.getMenu().add(R.string.probe).setOnMenuItemClickListener(item -> {
                begin(GameTask.PROBE);
                return true;
            });
            menu.getMenu().add(R.string.cast).setOnMenuItemClickListener(item -> {
                begin(GameTask.CAST);
                return true;
            });
        }
        menu.getMenu().add(R.string.food_entry).setOnMenuItemClickListener(item -> {
            startActivity(new Intent(this, FoodActivity.class));
            return true;
        });
        menu.getMenu().add(R.string.flower_entry).setOnMenuItemClickListener(item -> {
            startActivity(new Intent(this, FlowerActivity.class));
            return true;
        });
        menu.show();
    }

    private void showStatus(int message) {
        state.setVisibility(View.VISIBLE);
        state.setText(message);
    }

    private void refresh() {
        boolean up = Shizuku.pingBinder();
        boolean allowed = up && Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED;
        connect.setVisibility(allowed ? View.GONE : View.VISIBLE);
        actions.setVisibility(allowed ? View.VISIBLE : View.GONE);
        if (allowed) state.setVisibility(View.GONE);
        else showStatus(up ? R.string.authorize : R.string.offline);
        var prefs = getSharedPreferences("coastal", MODE_PRIVATE);
        long stamp = prefs.getLong("time", 0);
        TextView label = findViewById(R.id.last_run);
        findViewById(R.id.summary).setVisibility(stamp > 0 ? View.VISIBLE : View.GONE);
        if (stamp > 0) {
            String time = DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT)
                    .format(new Date(stamp));
            label.setText(getString(lastLabel(prefs), time));
        }
        TextView result = findViewById(R.id.result);
        result.setText(prefs.getString("last", getString(R.string.empty)));
    }

    private void begin(GameTask task) {
        try {
            // A failed shell launch must not leave an old catch on screen as the new result.
            if (!getSharedPreferences("coastal", MODE_PRIVATE).edit()
                    .putLong("time", System.currentTimeMillis()).putString("mode", task.mode)
                    .putString("last", getString(R.string.interrupted)).commit()) {
                showStatus(R.string.launch_failed);
                return;
            }
            task.launch(this);
        } catch (RemoteException | RuntimeException error) {
            showStatus(R.string.launch_failed);
            android.util.Log.e("MaaPetit", "Launch failed", error);
        }
    }

    @Override protected void onDestroy() {
        Shizuku.removeBinderReceivedListener(connected);
        Shizuku.removeBinderDeadListener(disconnected);
        Shizuku.removeRequestPermissionResultListener(permission);
        super.onDestroy();
    }
}
