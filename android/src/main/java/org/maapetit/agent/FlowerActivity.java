package org.maapetit.agent;

import android.app.Activity;
import android.os.Bundle;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.io.IOException;

/** A local replay surface. There is no screen capture or input service here. */
public final class FlowerActivity extends Activity {
    private static final String ROOT = "https://appassets.androidplatform.net/";
    private WebView page;

    public static final class Bridge {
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

    @Override protected void onDestroy() {
        page.removeJavascriptInterface("Flower");
        ((FrameLayout) page.getParent()).removeView(page);
        page.destroy();
        super.onDestroy();
    }
}
