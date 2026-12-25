package org.maapetit.agent;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.net.Uri;
import android.os.Bundle;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** A local replay surface. There is no screen capture or input service here. */
public final class FlowerActivity extends Activity {
    private static final String ROOT = "https://appassets.androidplatform.net/";
    private WebView page;

    private static final int SCREENSHOT = 1;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();

    public final class Bridge {
        @JavascriptInterface public void pickScreenshot() {
            runOnUiThread(() -> {
                Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE).setType("image/*");
                try {
                    startActivityForResult(pick, SCREENSHOT);
                } catch (android.content.ActivityNotFoundException missing) {
                    report("无法打开系统图片选择器。");
                }
            });
        }
        @JavascriptInterface public String stock(String json) { return FlowerPlan.stock(json); }
        @JavascriptInterface public String plan(String json) { return FlowerPlan.prepare(json); }
        @JavascriptInterface public String step(String json) { return FlowerPlan.step(json); }
        @JavascriptInterface public String touch(String json) { return FlowerPlan.touch(json); }
    }

    @Override protected void onCreate(Bundle savedState) {
        super.onCreate(savedState);
        page = new WebView(this);
        page.setBackgroundColor(0xfff9f8f1);
        FrameLayout content = new FrameLayout(this);
        content.setBackgroundColor(0xfff9f8f1);
        content.addView(page);
        content.setOnApplyWindowInsetsListener((view, insets) -> {
            view.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            return insets;
        });
        page.setWebViewClient(new WebViewClient() {
            // Give all three bundled files a single origin without enabling file access.
            @Override public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                String url = request.getUrl().toString();
                String type = switch (url) {
                    case ROOT + "index.html" -> "text/html";
                    case ROOT + "flower.css" -> "text/css";
                    case ROOT + "flower.js" -> "text/javascript";
                    default -> null;
                };
                if (type != null) {
                    try {
                        return new WebResourceResponse(type, "UTF-8",
                                getAssets().open(url.substring(ROOT.length())));
                    } catch (IOException missing) {
                        android.util.Log.e("MaaPetit", "Missing local asset", missing);
                    }
                }
                return new WebResourceResponse("text/plain", "UTF-8", null);
            }

            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                return true;
            }
        });
        page.getSettings().setAllowContentAccess(false);
        page.getSettings().setAllowFileAccess(false);
        page.getSettings().setBlockNetworkLoads(true);
        page.getSettings().setJavaScriptEnabled(true);
        page.addJavascriptInterface(new Bridge(), "Flower");
        setContentView(content);
        page.loadUrl(ROOT + "index.html");
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != SCREENSHOT) return;
        Uri uri = data == null ? null : data.getData();
        if (result != RESULT_OK || uri == null) {
            report("");
            return;
        }
        worker.execute(() -> {
            try {
                JSONArray cards = scan(uri);
                runOnUiThread(() -> {
                    if (!isDestroyed()) page.evaluateJavascript("reportScan(" + cards + ")", null);
                });
            } catch (IOException | JSONException | RuntimeException failure) {
                report("无法识别，请选择一张横屏花卉仓库原图。");
            }
        });
    }

    private void report(String message) {
        runOnUiThread(() -> {
            if (!isDestroyed()) page.evaluateJavascript("reportScan(" + JSONObject.quote(message) + ")", null);
        });
    }

    private byte[] asset(String name) throws IOException {
        try (InputStream input = getAssets().open(name)) {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            byte[] block = new byte[16384];
            for (int n; (n = input.read(block)) != -1;) bytes.write(block, 0, n);
            return bytes.toByteArray();
        }
    }

    private JSONArray scan(Uri uri) throws IOException, JSONException {
        if (!"content".equals(uri.getScheme())) throw new IOException("Expected a document");
        double[] aspect = new double[1];
        ImageDecoder.Source source = ImageDecoder.createSource(getContentResolver(), uri);
        Bitmap frame = ImageDecoder.decodeBitmap(source, (decoder, info, ignored) -> {
            aspect[0] = (double) info.getSize().getWidth() / info.getSize().getHeight();
            if (aspect[0] < 1.0 || aspect[0] > 3.5) throw new IllegalArgumentException("Expected landscape");
            decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
            decoder.setTargetSize(1280, 720);
        });
        int[] pixels = new int[1280 * 720];
        frame.getPixels(pixels, 0, 1280, 0, 0, 1280, 720);
        frame.recycle();
        int[] pairs = FlowerPlan.scan(asset("icons.bgr"), asset("digits.raw"), asset("labels.raw"),
                pixels, aspect[0]);
        JSONArray names = new JSONArray(new String(asset("names.json"), java.nio.charset.StandardCharsets.UTF_8));
        JSONArray cards = new JSONArray();
        for (int i = 0; i < pairs.length; i += 2) {
            int icon = pairs[i];
            cards.put(icon < 0 ? JSONObject.NULL : new JSONArray().put(names.getString(icon / 2))
                    .put(icon % 2 == 0).put(pairs[i + 1] == 0 ? JSONObject.NULL : pairs[i + 1]));
        }
        return cards;
    }

    @Override protected void onDestroy() {
        worker.shutdownNow();
        page.removeJavascriptInterface("Flower");
        ((FrameLayout) page.getParent()).removeView(page);
        page.destroy();
        super.onDestroy();
    }
}
