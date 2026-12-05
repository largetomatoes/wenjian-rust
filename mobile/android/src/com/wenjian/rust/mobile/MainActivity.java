package com.wenjian.rust.mobile;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.ActivityNotFoundException;
import android.net.Uri;
import android.os.Bundle;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.TextView;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

public final class MainActivity extends Activity {
    private static final int CHOOSE_BOOK = 43;
    private WebView webView;
    private String origin;
    private ValueCallback<Uri[]> pendingFile;

    private static native byte[] openLibrary(byte[] root, byte[] assets);

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        TextView loading = new TextView(this);
        loading.setGravity(android.view.Gravity.CENTER);
        loading.setText("正在打开问间…");
        setContentView(loading);
        start();
    }

    private void start() {
        new Thread(() -> {
            try {
                System.loadLibrary("wenjian_mobile");
                File resources = new File(getFilesDir(), "render-resources-44");
                File complete = new File(resources, ".complete");
                if (!complete.isFile()) {
                    copyAssets("pdf", new File(resources, "pdf"));
                    if (!complete.createNewFile() && !complete.isFile()) {
                        throw new IOException("无法保存阅读器资源。");
                    }
                }
                File library = new File(getFilesDir(), "library");
                byte[] response = openLibrary(
                    library.getAbsolutePath().getBytes(StandardCharsets.UTF_8),
                    resources.getAbsolutePath().getBytes(StandardCharsets.UTF_8)
                );
                if (response == null) throw new IOException("无法打开本机资料库。");
                String value = new String(response, StandardCharsets.UTF_8);
                Uri uri = Uri.parse(value);
                if (!"http".equals(uri.getScheme()) || !"127.0.0.1".equals(uri.getHost())) {
                    throw new IOException(value);
                }
                runOnUiThread(() -> {
                    if (isFinishing() || isDestroyed()) return;
                    origin = value;
                    loadReader();
                });
            } catch (IOException | RuntimeException | LinkageError error) {
                runOnUiThread(() -> displayError(error.getLocalizedMessage()));
            }
        }, "问间初始化").start();
    }

    private void copyAssets(String key, File destination) throws IOException {
        String[] children = getAssets().list(key);
        if (children != null && children.length > 0) {
            if (!destination.isDirectory() && !destination.mkdirs()) {
                throw new IOException("无法创建阅读器资源文件夹。");
            }
            for (String child : children) copyAssets(key + "/" + child, new File(destination, child));
        } else {
            try (InputStream input = getAssets().open(key);
                 FileOutputStream output = new FileOutputStream(destination)) {
                byte[] buffer = new byte[32 * 1024];
                int size;
                while ((size = input.read(buffer)) != -1) output.write(buffer, 0, size);
            }
        }
    }

    private void loadReader() {
        WebView reader = new WebView(this);
        reader.setBackgroundColor(0xfff3f5ef);
        reader.getSettings().setJavaScriptEnabled(true);
        reader.getSettings().setAllowFileAccess(false);
        reader.getSettings().setAllowContentAccess(true);
        reader.getSettings().setSupportMultipleWindows(false);
        reader.getSettings().setDomStorageEnabled(false);
        reader.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                return !request.isForMainFrame() || !request.getUrl().toString().startsWith(origin);
            }

            @Override
            public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
                cancelFileChoice();
                if (view == webView) webView = null;
                if (view.getParent() instanceof android.view.ViewGroup) {
                    ((android.view.ViewGroup)view.getParent()).removeView(view);
                }
                view.destroy();
                displayError("阅读界面意外退出，重新打开后可继续阅读。");
                return true;
            }
        });
        reader.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback,
                                             FileChooserParams params) {
                cancelFileChoice();
                pendingFile = callback;
                Intent choose = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra(Intent.EXTRA_MIME_TYPES, new String[]{
                        "application/pdf", "application/epub+zip", "application/octet-stream"
                    });
                try {
                    startActivityForResult(choose, CHOOSE_BOOK);
                } catch (ActivityNotFoundException error) {
                    cancelFileChoice();
                    displayError("这台手机没有可用的文件选择器。");
                }
                return true;
            }
        });
        webView = reader;
        setContentView(reader);
        reader.loadUrl(origin);
    }

    private void displayError(String reason) {
        if (isFinishing() || isDestroyed()) return;
        new AlertDialog.Builder(this).setTitle("问间").setMessage(reason)
            .setPositiveButton("重试", (dialog, button) -> {
                if (origin == null) start();
                else if (webView == null) loadReader();
                else webView.reload();
            })
            .setNegativeButton("退出", (dialog, button) -> finish()).show();
    }

    private void cancelFileChoice() {
        ValueCallback<Uri[]> callback = pendingFile;
        pendingFile = null;
        if (callback != null) callback.onReceiveValue(null);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != CHOOSE_BOOK || pendingFile == null) return;
        ValueCallback<Uri[]> callback = pendingFile;
        pendingFile = null;
        Uri uri = (result == RESULT_OK && data != null) ? data.getData() : null;
        callback.onReceiveValue(uri == null ? null : new Uri[]{uri});
    }

    @Override
    protected void onPause() {
        if (webView != null) webView.evaluateJavascript("window.wenjianPause?.()", null);
        super.onPause();
    }

    @Override
    public void onBackPressed() {
        if (webView == null) {
            super.onBackPressed();
            return;
        }
        webView.evaluateJavascript("window.wenjianMobileBack?.()", result -> {
            if (!"true".equals(result)) super.onBackPressed();
        });
    }

    @Override
    protected void onDestroy() {
        cancelFileChoice();
        if (webView != null) webView.destroy();
        super.onDestroy();
    }
}
