package io.github.sandeep332005.rustvault;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.window.OnBackInvokedDispatcher;

import java.io.File;
import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.ServerSocket;
import java.net.URL;
import java.util.Map;

/**
 * Rust Vault for Android: runs the bundled rust-vault engine on a free local port
 * against a vault folder in the app's storage, and shows its web UI full screen.
 *
 * The engine ships as lib/arm64-v8a/librustvault.so so Android installs it as an
 * executable in nativeLibraryDir (the only place an app may run its own binaries).
 */
public class MainActivity extends Activity {
    private static final int PICK_FILE = 1;

    private WebView web;
    private TextView status;
    private Process engine;
    private int port;
    private ValueCallback<Uri[]> pendingUpload;
    private final Handler ui = new Handler(Looper.getMainLooper());

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.parseColor("#131314"));
        web = new WebView(this);
        web.setBackgroundColor(Color.parseColor("#131314"));
        web.setVisibility(View.INVISIBLE);
        root.addView(web, new FrameLayout.LayoutParams(-1, -1));
        status = new TextView(this);
        status.setTextColor(Color.parseColor("#B9A9A8"));
        status.setTextSize(16);
        status.setGravity(Gravity.CENTER);
        status.setText("Opening your vault…");
        root.addView(status, new FrameLayout.LayoutParams(-1, -1));
        setContentView(root);

        // Android 15+ draws apps edge to edge: keep the UI clear of the bars and the keyboard.
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            int types = WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime();
            android.graphics.Insets i = Build.VERSION.SDK_INT >= 30 ? insets.getInsets(types) : android.graphics.Insets.NONE;
            v.setPadding(i.left, i.top, i.right, i.bottom);
            return WindowInsets.CONSUMED;
        });

        setUpWebView();
        setUpBack();
        new Thread(this::startEngine, "rust-vault-engine").start();
    }

    private void setUpWebView() {
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        s.setSupportMultipleWindows(false); // window.open (Help) opens in place; Back returns
        s.setMediaPlaybackRequiresUserGesture(true);

        web.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
                Uri u = req.getUrl();
                if (isEngine(u)) return false;
                // Links leaving the vault open in the browser, never inside the app.
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, u));
                } catch (ActivityNotFoundException ignored) {
                }
                return true;
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
                if (pendingUpload != null) pendingUpload.onReceiveValue(null);
                pendingUpload = callback;
                try {
                    startActivityForResult(params.createIntent(), PICK_FILE);
                } catch (ActivityNotFoundException e) {
                    pendingUpload = null;
                    return false;
                }
                return true;
            }
        });
    }

    private boolean isEngine(Uri u) {
        String h = u.getHost();
        return "http".equals(u.getScheme()) && ("localhost".equals(h) || "127.0.0.1".equals(h)) && u.getPort() == port;
    }

    private void setUpBack() {
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::goBack);
        }
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        goBack();
    }

    /** Back goes to the previous note first, then to the previous page (such as Help), then leaves. */
    private void goBack() {
        web.evaluateJavascript("window.rvAndroidBack ? rvAndroidBack() : false", went -> {
            if ("true".equals(went)) return;
            if (web.canGoBack()) web.goBack();
            else finish();
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request == PICK_FILE && pendingUpload != null) {
            pendingUpload.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(result, data));
            pendingUpload = null;
            return;
        }
        super.onActivityResult(request, result, data);
    }

    /** The vault: Android/data/<package>/files/Vault, reachable from a computer over USB. */
    private File vaultDir() {
        File base = getExternalFilesDir(null);
        if (base == null) base = getFilesDir();
        File v = new File(base, "Vault");
        if (!v.isDirectory() && !v.mkdirs()) v = new File(getFilesDir(), "Vault");
        v.mkdirs();
        return v;
    }

    private ProcessBuilder engineCommand(String... args) {
        String exe = new File(getApplicationInfo().nativeLibraryDir, "librustvault.so").getAbsolutePath();
        String[] cmd = new String[args.length + 1];
        cmd[0] = exe;
        System.arraycopy(args, 0, cmd, 1, args.length);
        ProcessBuilder pb = new ProcessBuilder(cmd).redirectErrorStream(true);
        Map<String, String> env = pb.environment();
        env.put("HOME", getFilesDir().getAbsolutePath());
        env.put("TMPDIR", getCacheDir().getAbsolutePath());
        pb.redirectOutput(new File(getCacheDir(), "engine.log"));
        return pb;
    }

    private void startEngine() {
        try {
            File vault = vaultDir();
            if (!new File(vault, ".rust-vault").exists() && !new File(vault, ".obsidian").exists()) {
                engineCommand("--vault", vault.getAbsolutePath(), "init").start().waitFor();
            }
            try (ServerSocket probe = new ServerSocket(0)) {
                port = probe.getLocalPort();
            }
            engine = engineCommand("--vault", vault.getAbsolutePath(), "web", "--port", String.valueOf(port)).start();

            String base = "http://localhost:" + port + "/";
            for (int i = 0; i < 150; i++) { // up to 15 s
                if (!engine.isAlive()) throw new IOException("the engine stopped (see engine.log)");
                if (ready(base + "api/vault-info")) {
                    ui.post(() -> {
                        web.loadUrl(base);
                        web.setVisibility(View.VISIBLE);
                        status.setVisibility(View.GONE);
                    });
                    return;
                }
                Thread.sleep(100);
            }
            throw new IOException("the engine did not start in time");
        } catch (Exception e) {
            ui.post(() -> status.setText("Rust Vault could not start:\n" + e.getMessage()));
        }
    }

    private static boolean ready(String url) {
        try {
            HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
            c.setConnectTimeout(300);
            c.setReadTimeout(1000);
            int code = c.getResponseCode();
            c.disconnect();
            return code == 200;
        } catch (IOException e) {
            return false;
        }
    }

    @Override
    protected void onDestroy() {
        if (engine != null) engine.destroy();
        web.destroy();
        super.onDestroy();
    }
}
