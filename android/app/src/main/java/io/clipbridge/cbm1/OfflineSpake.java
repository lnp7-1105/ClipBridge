package io.clipbridge.cbm1;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.webkit.ConsoleMessage;
import android.webkit.CookieManager;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

final class OfflineSpake implements Protocol.Spake {
    private static final Pattern OUTPUT = Pattern.compile(
            "\"(CBP1\\.[0-9a-f]{32}\\.proof\\.04[0-9a-f]{192})\\.([0-9a-f]{32})\\.([0-9a-f]{64})\"");
    private final Context context;
    private final Relay.Guard guard;
    private final Handler main = new Handler(Looper.getMainLooper());
    private WebView view;
    private CompletableFuture<String> pending;

    OfflineSpake(Context context, Relay.Guard guard) {
        this.context = context;
        this.guard = guard;
    }

    @Override
    public Protocol.Proof respond(String offer, String code) throws Problem {
        Problem.require(Wire.OFFER.matcher(offer).matches() && Wire.CODE.matcher(code).matches());
        String page;
        try (InputStream asset = context.getAssets().open("cbp1.html")) {
            // Asset size is build controlled. Read in a way supported by all target API levels.
            page = new String(readAsset(asset), java.nio.charset.StandardCharsets.UTF_8);
        } catch (IOException e) {
            throw new Problem("设备无法打开本地配对页面。");
        }
        CompletableFuture<String> output = new CompletableFuture<>();
        main.post(() -> start(page, offer, code, output));
        try {
            String value = output.get(10, TimeUnit.SECONDS);
            guard.check();
            Matcher m = OUTPUT.matcher(value);
            Problem.require(m.matches());
            return new Protocol.Proof(m.group(1), m.group(2), m.group(3));
        } catch (ExecutionException | TimeoutException e) {
            throw new Problem("本地数字配对失败。请检查设备的 WebView。");
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new Problem("配对已取消。");
        } finally {
            main.post(() -> {
                if (pending == output) close();
            });
        }
    }

    private static byte[] readAsset(InputStream input) throws IOException {
        java.io.ByteArrayOutputStream bytes = new java.io.ByteArrayOutputStream();
        byte[] buffer = new byte[4096];
        for (int n; (n = input.read(buffer)) != -1;) bytes.write(buffer, 0, n);
        return bytes.toByteArray();
    }

    @SuppressWarnings("deprecation") // Explicitly disable legacy file-URL access switches.
    private void start(String page, String offer, String code, CompletableFuture<String> output) {
        try {
            guard.check();
            Problem.require(view == null);
            pending = output;
            view = new WebView(context);
            WebView.setWebContentsDebuggingEnabled(false);
            CookieManager.getInstance().setAcceptCookie(false);
            CookieManager.getInstance().setAcceptThirdPartyCookies(view, false);
            WebSettings s = view.getSettings();
            s.setAllowFileAccess(false);
            s.setAllowContentAccess(false);
            s.setAllowFileAccessFromFileURLs(false);
            s.setAllowUniversalAccessFromFileURLs(false);
            s.setBlockNetworkLoads(true);
            s.setBlockNetworkImage(true);
            s.setLoadsImagesAutomatically(false);
            s.setDomStorageEnabled(false);
            s.setDatabaseEnabled(false);
            s.setCacheMode(WebSettings.LOAD_NO_CACHE);
            s.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
            s.setJavaScriptCanOpenWindowsAutomatically(false);
            s.setSupportMultipleWindows(false);
            s.setJavaScriptEnabled(true);
            view.setWebChromeClient(new WebChromeClient() {
                @Override public boolean onConsoleMessage(ConsoleMessage message) { return true; }
            });
            view.setWebViewClient(new WebViewClient() {
                private boolean started;

                @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                    return true;
                }

                @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
                    return new WebResourceResponse("text/plain", "UTF-8",
                            403, "Blocked", java.util.Collections.emptyMap(),
                            new ByteArrayInputStream(new byte[0]));
                }

                @Override public void onPageFinished(WebView v, String url) {
                    if (started || pending != output || !url.equals("about:blank")) return;
                    started = true;
                    // Strict alphabet checks occurred before interpolation.
                    v.evaluateJavascript("globalThis.cbmRespond('" + offer + "','" + code + "')",
                            value -> output.complete(value == null ? "null" : value));
                }
            });
            view.loadDataWithBaseURL("about:blank", page, "text/html", "UTF-8", "about:blank");
        } catch (RuntimeException | Problem e) {
            output.complete("null");
        }
    }

    // Main thread only. No app or page settings survive in the WebView instance.
    void close() {
        if (pending != null) pending.complete("null");
        pending = null;
        if (view != null) {
            view.stopLoading();
            view.destroy();
            view = null;
        }
    }
}
