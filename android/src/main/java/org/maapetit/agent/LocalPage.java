package org.maapetit.agent;

import android.app.Activity;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.io.IOException;
import java.util.Arrays;
import java.util.function.Consumer;

/** Serve only the listed APK assets, with file, content and network access disabled. */
final class LocalPage {
    private static final String ROOT = "https://appassets.androidplatform.net/";

    static WebView open(Activity activity, Consumer<WebView> connect, String... files) {
        WebView page = new WebView(activity);
        page.setBackgroundColor(0xfff9f8f1);
        FrameLayout content = new FrameLayout(activity);
        content.setBackgroundColor(0xfff9f8f1);
        content.addView(page);
        content.setOnApplyWindowInsetsListener((view, insets) -> {
            view.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            return insets;
        });
        var allowed = Arrays.asList(files);
        page.setWebViewClient(new WebViewClient() {
            @Override public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                String url = request.getUrl().toString();
                if (url.startsWith(ROOT) && allowed.contains(url.substring(ROOT.length()))) {
                    String type = url.endsWith(".js") ? "text/javascript"
                            : url.endsWith(".css") ? "text/css" : "text/html";
                    try {
                        return new WebResourceResponse(type, "UTF-8",
                                activity.getAssets().open(url.substring(ROOT.length())));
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
        connect.accept(page);
        activity.setContentView(content);
        page.loadUrl(ROOT + files[0]);
        return page;
    }

    static void destroy(WebView page) {
        ((FrameLayout) page.getParent()).removeView(page);
        page.destroy();
    }
}
