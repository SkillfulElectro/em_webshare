package com.FC.EmWebShare;

import android.app.Activity;
import android.content.*;
import android.content.res.ColorStateList;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.database.Cursor;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.*;
import android.provider.OpenableColumns;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextUtils;
import android.text.method.PasswordTransformationMethod;
import android.view.*;
import android.view.inputmethod.InputMethodManager;
import android.widget.*;
import java.io.*;
import java.util.*;

public class MainActivity extends Activity implements View.OnClickListener {
    private static final int REQ_PICK_FILE = 1;
    private static final int REQ_SAVE_FILE = 2;

    private HttpServer server;
    private boolean serverRunning = false;

    private Button btnStartStop, btnRefresh, btnAddFile, btnTogglePwd;
    private TextView statusText, appNotification, urlText;
    private EditText inputPassword;
    private EditText inputPort;
    private int requestedPort = 0; // 0 = left blank, use the default candidate list
    private CheckBox checkboxPassword;
    private CheckBox checkboxMaxSpeed;
    private CheckBox checkboxHttps;
    private Button btnRegenCert, btnExportCert;
    private LinearLayout fileListContainer;

    private EditText inputUsername, inputChatMessage;
    private Button btnSendChat;
    private ScrollView chatScrollView;
    private LinearLayout chatMessages;

    private LinearLayout uploadProgressContainer;
    private final Map<String, LinearLayout> uploadProgressViews = new LinkedHashMap<>();
    private final Map<String, Long> uploadStartTimes = new HashMap<>();
    private final Map<String, Long> uploadStartBytes = new HashMap<>();

    private File cacheDir;
    private SharedPreferences prefs;
    // Preferred port first, then fallbacks in case it's already in use.
    private static final int[] PORT_CANDIDATES = { 8000, 8089, 2000, 1028, 0 };
    private int serverPort = -1;
    private volatile int chatOffset = 0; // written by the WS thread, read only there too
    private final Set<String> pendingOwnMessages = Collections.synchronizedSet(new HashSet<String>());
    private File pendingSaveFile;
    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;
    // Whether the user wants full power held at all times rather than just
    // during transfers. Tracked separately from the per-transfer acquire/
    // release in setTransferListener() below, since both share the same
    // reference-counted lock objects: this flag makes sure Max Speed only
    // ever contributes its own single +1 to that count, regardless of how
    // many times the checkbox is toggled or transfers overlap it.
    private boolean maxSpeedEnabled = false;
    private boolean maxSpeedLockHeld = false;
    private boolean httpsEnabled = false;
    private ConnectivityManager.NetworkCallback networkCallback;

    private final Handler handler      = new Handler(Looper.getMainLooper());
    private final Handler notifHandler = new Handler(Looper.getMainLooper());
    private Runnable pollRunnable;
    private final Runnable hideNotif = new Runnable() {
        public void run() { appNotification.setVisibility(View.GONE); }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_main);

        cacheDir = new File(getCacheDir(), "shared");
        cacheDir.mkdirs();
        prefs = getSharedPreferences("emwebshare", MODE_PRIVATE);

        statusText              = findViewById(R.id.status_text);
        btnStartStop            = findViewById(R.id.btn_start_stop);
        urlText                 = findViewById(R.id.url_https);
        btnRefresh              = findViewById(R.id.btn_refresh);
        btnAddFile              = findViewById(R.id.btn_add_file);
        btnTogglePwd            = findViewById(R.id.btn_toggle_password_visibility);
        btnRegenCert            = findViewById(R.id.btn_regen_cert);
        btnExportCert           = findViewById(R.id.btn_export_cert);
        inputPassword           = findViewById(R.id.input_password);
        inputPort               = findViewById(R.id.input_port);
        checkboxPassword        = findViewById(R.id.checkbox_password);
        checkboxMaxSpeed        = findViewById(R.id.checkbox_max_speed);
        checkboxHttps           = findViewById(R.id.checkbox_https);
        fileListContainer       = findViewById(R.id.file_list_container);
        appNotification         = findViewById(R.id.app_notification);
        uploadProgressContainer = findViewById(R.id.upload_progress_container);
        inputUsername           = findViewById(R.id.input_username);
        inputChatMessage        = findViewById(R.id.input_chat_message);
        btnSendChat             = findViewById(R.id.btn_send_chat);
        chatScrollView          = findViewById(R.id.chat_scroll);
        chatMessages            = findViewById(R.id.chat_messages);

        btnStartStop.setOnClickListener(this);
        btnRefresh.setOnClickListener(this);
        btnAddFile.setOnClickListener(this);
        btnTogglePwd.setOnClickListener(this);
        btnRegenCert.setOnClickListener(this);
        btnExportCert.setOnClickListener(this);
        btnSendChat.setOnClickListener(this);
        urlText.setOnClickListener(new View.OnClickListener() {
            public void onClick(View v) { copyUrlToClipboard(urlText); }
        });

        inputPassword.setText(prefs.getString("password", ""));
        inputPort.setText(prefs.getString("port", ""));
        boolean req = prefs.getBoolean("require", false);
        checkboxPassword.setChecked(req);
        togglePasswordRow(req);
        inputUsername.setText(prefs.getString("chat_username", ""));

        checkboxPassword.setOnCheckedChangeListener(new CompoundButton.OnCheckedChangeListener() {
            public void onCheckedChanged(CompoundButton btn, boolean checked) {
                prefs.edit().putBoolean("require", checked).apply();
                togglePasswordRow(checked);
                if (serverRunning) server.setPassword(inputPassword.getText().toString(), checked);
            }
        });

        maxSpeedEnabled = prefs.getBoolean("max_speed", false);
        checkboxMaxSpeed.setChecked(maxSpeedEnabled);
        checkboxMaxSpeed.setOnCheckedChangeListener(new CompoundButton.OnCheckedChangeListener() {
            public void onCheckedChanged(CompoundButton btn, boolean checked) {
                prefs.edit().putBoolean("max_speed", checked).apply();
                setMaxSpeedMode(checked); // takes effect immediately, server running or not
            }
        });

        httpsEnabled = prefs.getBoolean("https_enabled", false);
        checkboxHttps.setChecked(httpsEnabled);
        checkboxHttps.setOnCheckedChangeListener(new CompoundButton.OnCheckedChangeListener() {
            public void onCheckedChanged(CompoundButton btn, boolean checked) {
                prefs.edit().putBoolean("https_enabled", checked).apply();
                httpsEnabled = checked;
                if (serverRunning) {
                    // A protocol switch can't be applied to an already-bound
                    // socket — restart is the only way to make it take effect
                    // immediately, so do that automatically rather than
                    // leaving the checkbox looking like it did nothing.
                    stopServer();
                    startServer();
                }
            }
        });
        inputUsername.setOnFocusChangeListener(new View.OnFocusChangeListener() {
            public void onFocusChange(View v, boolean hasFocus) {
                if (!hasFocus)
                    prefs.edit().putString("chat_username",
                            inputUsername.getText().toString().trim()).apply();
            }
        });

        // Allow multi-line messages (Enter inserts a newline; Send button sends)
        // and remove any max-length cap on the input field.
        inputChatMessage.setSingleLine(false);
        inputChatMessage.setInputType(
                InputType.TYPE_CLASS_TEXT
                | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        inputChatMessage.setMinLines(1);
        inputChatMessage.setMaxLines(5);
        inputChatMessage.setHorizontallyScrolling(false);
        inputChatMessage.setVerticalScrollBarEnabled(true);
        inputChatMessage.setFilters(new InputFilter[0]);

        adjustForScreenSize();
        refreshFileList();

        pollRunnable = new Runnable() {
            public void run() {
                if (serverRunning) refreshFileList();
                handler.postDelayed(this, 3000);
            }
        };

        registerNetworkWatcher();
    }

    /**
     * Watches for network changes (e.g. WiFi <-> mobile data) and refreshes the
     * displayed IP accordingly. The server itself doesn't need to rebind —
     * it's already listening on all interfaces (0.0.0.0) — only the address
     * shown to the user needs to track whichever interface is now active.
     */
    private void registerNetworkWatcher() {
        ConnectivityManager cm = (ConnectivityManager) getSystemService(Context.CONNECTIVITY_SERVICE);
        if (cm == null) return;
        networkCallback = new ConnectivityManager.NetworkCallback() {
            public void onAvailable(Network network) { refreshDisplayedUrl(); }
            public void onLost(Network network) { refreshDisplayedUrl(); }
            public void onLinkPropertiesChanged(Network network, LinkProperties lp) { refreshDisplayedUrl(); }
        };
        try { cm.registerDefaultNetworkCallback(networkCallback); } catch (Exception ignored) {}
    }

    private void unregisterNetworkWatcher() {
        if (networkCallback == null) return;
        ConnectivityManager cm = (ConnectivityManager) getSystemService(Context.CONNECTIVITY_SERVICE);
        try { if (cm != null) cm.unregisterNetworkCallback(networkCallback); } catch (Exception ignored) {}
        networkCallback = null;
    }

    private void refreshDisplayedUrl() {
        handler.post(new Runnable() {
            public void run() {
                if (!serverRunning || urlText == null || serverPort <= 0) return;
                // Small delay: right after a network switch, getLocalIpAddress()
                // can briefly still report the old interface until Android
                // finishes tearing it down.
                handler.postDelayed(new Runnable() {
                    public void run() {
                        if (!serverRunning) return;
                        String ip = Utils.getLocalIpAddress(MainActivity.this);
                        String url = ((server != null && server.isHttps()) ? "https://" : "http://") + ip + ":" + serverPort;
                        urlText.setText(url);
                        urlText.setTag(url);
                    }
                }, 400);
            }
        });
    }

    private void togglePasswordRow(boolean show) {
        inputPassword.setVisibility(show ? View.VISIBLE : View.GONE);
        btnTogglePwd.setVisibility(show ? View.VISIBLE : View.GONE);
    }

    private void adjustForScreenSize() {
        android.util.DisplayMetrics dm = getResources().getDisplayMetrics();
        float screenHDp = dm.heightPixels / dm.density;
        int msgHDp = Math.max(120, Math.min(240, (int)(screenHDp * 0.25f)));
        ViewGroup.LayoutParams lp = chatScrollView.getLayoutParams();
        lp.height = dpToPx(msgHDp);
        chatScrollView.setLayoutParams(lp);
    }

    // Android does NOT clear focus or hide the keyboard automatically when
    // you tap outside a focused EditText — that has to be wired up
    // explicitly, which this app never did. This override catches every
    // touch anywhere in the app; if one lands outside the currently focused
    // text field (password, username, or chat message), it releases focus
    // and hides the keyboard, exactly like tapping away is expected to do.
    @Override
    public boolean dispatchTouchEvent(MotionEvent event) {
        if (event.getAction() == MotionEvent.ACTION_DOWN) {
            View focused = getCurrentFocus();
            if (focused instanceof EditText) {
                Rect r = new Rect();
                focused.getGlobalVisibleRect(r);
                if (!r.contains((int) event.getRawX(), (int) event.getRawY())) {
                    focused.clearFocus();
                    hideKeyboard(focused);
                }
            }
        }
        return super.dispatchTouchEvent(event);
    }

    private void hideKeyboard(View v) {
        InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
        if (imm != null) imm.hideSoftInputFromWindow(v.getWindowToken(), 0);
    }

    @Override
    public void onClick(View v) {
        if      (v == btnStartStop) { if (serverRunning) stopServer(); else startServer(); }
        else if (v == btnRefresh)   refreshFileList();
        else if (v == btnAddFile)   pickFiles();
        else if (v == btnTogglePwd) togglePwdVisibility();
        else if (v == btnRegenCert) regenerateCert();
        else if (v == btnExportCert) exportCert();
        else if (v == btnSendChat)  doSendChatMessage();
    }

    // =====================================================================
    //  SERVER
    // =====================================================================
    /** 0 = field left blank (use the default list), -1 = not a usable port, otherwise the port typed. */
    private int readPortField() {
        String t = inputPort.getText().toString().trim();
        if (t.isEmpty()) return 0;
        try {
            int p = Integer.parseInt(t);
            // Below 1024 is reserved — a normal app can't bind those on Android.
            return (p >= 1024 && p <= 65535) ? p : -1;
        } catch (NumberFormatException e) { return -1; }
    }

    private void startServer() {
        int typed = readPortField();
        if (typed < 0) {
            showAppMessage("Port must be a number from 1024 to 65535", true);
            return;
        }
        requestedPort = typed;
        // A port the user typed is used as-is, with no silent fallback to some
        // other port — if it's taken, they should hear that, not quietly end
        // up on a different address than the one they chose.
        final int[] candidates = typed > 0 ? new int[]{ typed } : PORT_CANDIDATES;

        btnStartStop.setEnabled(false);
        inputPort.setEnabled(false); // changing it mid-run would do nothing until a restart
        statusText.setText("Starting server\u2026");

        new Thread(new Runnable() {
            public void run() {
                HttpServer newServer = null;
                Exception failure = null;
                try {
                    newServer = new HttpServer(candidates[0], cacheDir, getAssets());
                    try {
                        String ip = Utils.getLocalIpAddress(MainActivity.this);
                        SelfSignedCert.Bundle bundle = SelfSignedCert.prepare(MainActivity.this, ip);
                        newServer.setSslContext(bundle.serverContext);
                        newServer.setHttpsPrimary(httpsEnabled);
                        newServer.setCertPem(bundle.pem.getBytes("US-ASCII"));
                    } catch (Exception certFailure) {
                        if (httpsEnabled) {
                            // HTTPS was supposed to actually be serving this
                            // session — no cert means it genuinely can't, so
                            // this really is a fatal startup failure.
                            throw certFailure;
                        }
                        // HTTPS isn't the active mode — plain HTTP still works
                        // fine without a cert, it just won't be able to
                        // redirect a stale https:// link this session.
                    }

                    newServer.prepareAndBind(candidates);
                } catch (Exception e) { failure = e; }

                final HttpServer finalServer = newServer;
                final Exception finalFailure = failure;
                handler.post(new Runnable() {
                    public void run() { onServerReady(finalServer, finalFailure); }
                });
            }
        }).start();
    }

    private void onServerReady(HttpServer newServer, Exception failure) {
        btnStartStop.setEnabled(true);
        if (newServer == null) {
            inputPort.setEnabled(true);
            String why = failure != null ? failure.getMessage() : "unknown error";
            if (requestedPort > 0 && failure instanceof java.io.IOException) {
                why = "port " + requestedPort + " is unavailable (already in use?)";
            }
            showAppMessage("Couldn't start server: " + why, true);
            statusText.setText("Server stopped");
            return;
        }

        server     = newServer;
        serverPort = server.getBoundPort();

        server.setPassword(inputPassword.getText().toString(), checkboxPassword.isChecked());

        PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "EMWebShare:Server");

        // PARTIAL_WAKE_LOCK only keeps the CPU awake — it does nothing for the
        // WiFi radio. Without this, Android lets the WiFi chip drop into a
        // low-power polling mode, which is a well-known cause of a "fast" WiFi
        // link (e.g. 276 Mbps) delivering only single-digit Mbps in practice.
        WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
        if (wm != null) {
            wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "EMWebShare:Server");
        }

        // If Max Speed was already turned on (from a previous session, or
        // toggled while the server was stopped), apply it now that the lock
        // objects actually exist.
        maxSpeedLockHeld = false;
        setMaxSpeedMode(maxSpeedEnabled);

        // Neither lock is acquired here anymore. Acquiring them for the
        // entire time the server merely sits listening — which, in normal
        // use, is the overwhelming majority of a session — was the actual
        // battery cost: full CPU wakefulness and full-power WiFi around the
        // clock even when nobody was transferring anything. Instead, only
        // acquire them while bytes are actually moving, using the exact
        // same duration as the real transfer, so peak transfer speed is
        // completely unaffected — it's the idle time in between that now
        // gets to sleep normally. WakeLock/WifiLock are reference-counted
        // by default, so overlapping uploads/downloads acquiring and
        // releasing from different threads is handled safely by Android
        // itself; every start here is matched by exactly one end via a
        // try/finally on the server side, so the count always balances.
        server.setTransferListener(new HttpServer.TransferListener() {
            public void onTransferStart() {
                if (wakeLock != null) wakeLock.acquire();
                if (wifiLock != null) wifiLock.acquire();
            }
            public void onTransferEnd() {
                try { if (wakeLock != null) wakeLock.release(); } catch (RuntimeException ignored) {}
                try { if (wifiLock != null) wifiLock.release(); } catch (RuntimeException ignored) {}
            }
        });

        new Thread(server).start();
        serverRunning = true;

        String ip = Utils.getLocalIpAddress(this);
        String url = (server.isHttps() ? "https://" : "http://") + ip + ":" + serverPort;

        statusText.setText("Server running");
        urlText.setText(url);
        urlText.setTag(url);
        urlText.setVisibility(View.VISIBLE);
        btnStartStop.setText("STOP SERVER");
        btnStartStop.setBackgroundResource(R.drawable.btn_rounded_red);

        chatMessages.removeAllViews();
        handler.postDelayed(pollRunnable, 3000);
        SSEManager.getInstance().addListener(sseListener);
        new Thread(new Runnable() { public void run() { fetchChatHistory(); } }).start(); // catch up on anything sent before this tab connected
    }

    private void stopServer() {
        if (server != null) server.stop();
        serverRunning = false;
        inputPort.setEnabled(true);
        SSEManager.getInstance().removeListener(sseListener);
        // Loop-release rather than a single release(): since the locks are
        // reference-counted, an in-flight transfer at the moment of stopping
        // could leave the count above 1. Releasing until isHeld() is false
        // guarantees both are fully let go no matter how many un-matched
        // acquires might still be outstanding.
        if (wakeLock != null) { while (wakeLock.isHeld()) wakeLock.release(); wakeLock = null; }
        if (wifiLock != null) { while (wifiLock.isHeld()) wifiLock.release(); wifiLock = null; }
        maxSpeedLockHeld = false;
        handler.removeCallbacks(pollRunnable);

        statusText.setText("Server stopped");
        btnStartStop.setText("START SERVER");
        btnStartStop.setBackgroundResource(R.drawable.btn_rounded);
        urlText.setVisibility(View.GONE);

        File[] files = cacheDir.listFiles();
        if (files != null) for (File f : files) f.delete();

        uploadProgressViews.clear(); uploadStartTimes.clear(); uploadStartBytes.clear();
        uploadProgressContainer.removeAllViews();
        chatMessages.removeAllViews();
        refreshFileList();
    }

    // Applies (or lifts) the Max Speed preference immediately, whether the
    // server is running or not, and whether it was already running when the
    // checkbox was toggled. maxSpeedLockHeld makes sure this only ever adds
    // or removes ONE reference to the shared, reference-counted lock objects
    // — the same objects onTransferStart()/onTransferEnd() above acquire and
    // release per-transfer — so the two mechanisms never fight over the
    // count or leave it unbalanced.
    private void setMaxSpeedMode(boolean on) {
        maxSpeedEnabled = on;
        if (wakeLock == null) return; // no server session yet — preference is saved, applied on next start
        if (on && !maxSpeedLockHeld) {
            wakeLock.acquire();
            if (wifiLock != null) wifiLock.acquire();
            maxSpeedLockHeld = true;
        } else if (!on && maxSpeedLockHeld) {
            try { wakeLock.release(); } catch (RuntimeException ignored) {}
            try { if (wifiLock != null) wifiLock.release(); } catch (RuntimeException ignored) {}
            maxSpeedLockHeld = false;
        }
    }

    /** Deletes the cached certificate and generates a fresh one, restarting the server if needed to pick it up. */
    private void regenerateCert() {
        btnRegenCert.setEnabled(false);
        final String prevStatus = statusText.getText().toString();
        statusText.setText("Regenerating certificate\u2026");

        new Thread(new Runnable() {
            public void run() {
                Exception failure = null;
                try {
                    String ip = Utils.getLocalIpAddress(MainActivity.this);
                    SelfSignedCert.regenerateLeaf(MainActivity.this, ip); // actually forces a fresh leaf now, not just re-touching the untouched root
                } catch (Exception e) { failure = e; }

                final Exception finalFailure = failure;
                handler.post(new Runnable() {
                    public void run() {
                        btnRegenCert.setEnabled(true);
                        if (finalFailure != null) {
                            statusText.setText(prevStatus);
                            showAppMessage("Failed to regenerate certificate", true);
                            return;
                        }
                        // No new browser warning after this is CORRECT if the
                        // root CA is already installed as trusted — a fresh
                        // leaf signed by that same root is automatically
                        // trusted too. That's the entire point of splitting
                        // root/leaf: this button working silently, with no
                        // warning, IS it working.
                        showAppMessage("Certificate regenerated");
                        if (serverRunning && httpsEnabled) {
                            // The already-bound socket is still using the old
                            // cert �� restart is the only way to pick up the new one.
                            stopServer();
                            startServer();
                        } else {
                            statusText.setText(prevStatus);
                        }
                    }
                });
            }
        }).start();
    }

    /** Ensures a cert exists, then lets the user pick exactly where to save it via the standard document picker. */
    private void exportCert() {
        btnExportCert.setEnabled(false);
        final String prevStatus = statusText.getText().toString();
        statusText.setText("Preparing certificate\u2026");

        new Thread(new Runnable() {
            public void run() {
                Exception failure = null;
                try {
                    String ip = Utils.getLocalIpAddress(MainActivity.this);
                    byte[] pem = SelfSignedCert.getCertPem(MainActivity.this, ip).getBytes("US-ASCII");
                    File out = new File(getFilesDir(), "EMWebShare.crt");
                    FileOutputStream fos = new FileOutputStream(out);
                    try { fos.write(pem); } finally { fos.close(); }
                } catch (Exception e) { failure = e; }

                final Exception finalFailure = failure;
                handler.post(new Runnable() {
                    public void run() {
                        btnExportCert.setEnabled(true);
                        statusText.setText(prevStatus);
                        if (finalFailure != null) {
                            showAppMessage("Failed to prepare certificate", true);
                            return;
                        }
                        pendingSaveFile = new File(getFilesDir(), "EMWebShare.crt");
                        Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                        i.addCategory(Intent.CATEGORY_OPENABLE);
                        i.setType("application/x-x509-ca-cert");
                        i.putExtra(Intent.EXTRA_TITLE, "EMWebShare.crt");
                        startActivityForResult(i, REQ_SAVE_FILE);
                    }
                });
            }
        }).start();
    }

    // =====================================================================
    //  SSE LISTENER  (uses 127.0.0.1 — always works regardless of WiFi)
    // =====================================================================
    // Registered directly with SSEManager (see startServer/stopServer below)
    // instead of polling this app's own server over HTTP for events —
    // that was a persistent TCP+TLS connection open for the app's entire
    // runtime, to receive broadcasts from code running in this SAME
    // process. dispatch() already does its own UI-thread marshaling, so
    // this can be handed straight to it regardless of which thread the
    // broadcast actually happened on.
    private final SSEManager.Listener sseListener = new SSEManager.Listener() {
        public void onEvent(String event, String data) { dispatch(event, data); }
    };

    /** Renders an incoming chat message unless it's the echo of one shown optimistically already. */
    private void renderIncomingChatMessage(String json) {
        String user = extractJsonStr(json, "username");
        String msg  = extractJsonStr(json, "message");
        String fp   = user + "\u0001" + msg;
        if (pendingOwnMessages.remove(fp)) return;
        appendChatMessage(json);
    }

    private void dispatch(final String ev, final String data) {
        runOnUiThread(new Runnable() {
            public void run() {
                if ("file_added".equals(ev) || "file_deleted".equals(ev)) {
                    refreshFileList();
                } else if ("chat_message".equals(ev)) {
                    renderIncomingChatMessage(data);
                    chatOffset++;
                } else if ("upload_progress".equals(ev)) {
                    handleUploadProgress(data);
                }
            }
        });
    }

    // =====================================================================
    //  UPLOAD PROGRESS UI
    // =====================================================================
    private void handleUploadProgress(String json) {
        String filename = extractJsonStr(json, "filename");
        if (filename == null || filename.isEmpty()) return;

        boolean done      = json.contains("\"done\":true");
        boolean cancelled = json.contains("\"cancelled\":true");
        long loaded  = parseLong(json, "loaded");
        long total   = parseLong(json, "total");

        if (done) {
            LinearLayout v = uploadProgressViews.remove(filename);
            uploadStartTimes.remove(filename);
            uploadStartBytes.remove(filename);
            if (v != null) uploadProgressContainer.removeView(v);
            if (cancelled) {
                showAppMessage("Cancelled: " + truncateFilename(filename));
            } else {
                // Small delay then refresh so renamed file appears
                handler.postDelayed(new Runnable() { public void run() { refreshFileList(); } }, 300);
            }
        } else {
            showOrUpdateProgress(filename, loaded, total);
        }
    }

    private void showOrUpdateProgress(String filename, long loaded, long total) {
        LinearLayout v = uploadProgressViews.get(filename);
        if (v == null) {
            // Skip UI for small/fast files that arrive before first real progress tick
            if (loaded == 0) return;
            v = createProgressView(filename);
            uploadProgressContainer.addView(v);
            uploadProgressViews.put(filename, v);
            uploadStartTimes.put(filename, System.currentTimeMillis());
            uploadStartBytes.put(filename, loaded);
        }
        float speed = 0;
        Long t0 = uploadStartTimes.get(filename), b0 = uploadStartBytes.get(filename);
        if (t0 != null && b0 != null) {
            long elapsed = System.currentTimeMillis() - t0;
            if (elapsed > 400) speed = (loaded - b0) * 1000f / elapsed;
        }
        updateProgressView(v, loaded, total, speed);
    }

    private LinearLayout createProgressView(String filename) {
        final String fname = filename;
        int p4 = dpToPx(4), p8 = dpToPx(8), p12 = dpToPx(12);
        LinearLayout c = new LinearLayout(this);
        c.setOrientation(LinearLayout.VERTICAL);
        c.setBackgroundColor(0x0a00d2ff);
        c.setPadding(p12, p8, p12, p8);
        LinearLayout.LayoutParams cp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
        cp.setMargins(0, 0, 0, p4); c.setLayoutParams(cp);

        // Row 1
        LinearLayout r1 = row(LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
        TextView nameV = new TextView(this);
        nameV.setTag("name");
        nameV.setLayoutParams(new LinearLayout.LayoutParams(
                0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        nameV.setTextColor(0xffcccccc); nameV.setTextSize(12f);
        nameV.setSingleLine(true); nameV.setEllipsize(TextUtils.TruncateAt.END);
        nameV.setText("\u2b06  " + truncateFilename(filename));
        r1.addView(nameV);
        TextView pctV = new TextView(this);
        pctV.setTag("pct"); pctV.setTextColor(0xff00d2ff); pctV.setTextSize(12f);
        pctV.setText("0%"); r1.addView(pctV);

        TextView cancelBtn = new TextView(this);
        cancelBtn.setText("\u2715");
        cancelBtn.setTextColor(0xffff003c);
        cancelBtn.setTextSize(15f);
        cancelBtn.setTypeface(null, android.graphics.Typeface.BOLD);
        cancelBtn.setGravity(Gravity.CENTER);
        cancelBtn.setBackgroundResource(R.drawable.btn_rounded_red);
        cancelBtn.setPadding(dpToPx(10), dpToPx(6), dpToPx(10), dpToPx(6));
        LinearLayout.LayoutParams cbp = new LinearLayout.LayoutParams(
                dpToPx(40), dpToPx(32));
        cbp.setMargins(dpToPx(8), 0, 0, 0);
        cancelBtn.setLayoutParams(cbp);
        cancelBtn.setOnClickListener(new View.OnClickListener() {
            public void onClick(View v) {
                if (server != null) server.cancelUpload(fname);
                showAppMessage("Cancelling: " + truncateFilename(fname));
            }
        });
        r1.addView(cancelBtn);
        c.addView(r1);

        // Progress bar
        ProgressBar pb = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        pb.setTag("bar"); pb.setMax(10000); pb.setProgress(0);
        if (Build.VERSION.SDK_INT >= 21) {
            pb.setProgressTintList(ColorStateList.valueOf(0xff00d2ff));
            pb.setProgressBackgroundTintList(ColorStateList.valueOf(0x1affffff));
        }
        LinearLayout.LayoutParams pbp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dpToPx(5));
        pbp.setMargins(0, p4, 0, p4); pb.setLayoutParams(pbp);
        c.addView(pb);

        // Row 2
        LinearLayout r2 = row(LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
        TextView sizeV = new TextView(this);
        sizeV.setTag("size");
        sizeV.setLayoutParams(new LinearLayout.LayoutParams(
                0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        sizeV.setTextColor(0xff555555); sizeV.setTextSize(11f); sizeV.setText("-- / --");
        r2.addView(sizeV);
        TextView speedV = new TextView(this);
        speedV.setTag("speed"); speedV.setTextColor(0xff555555);
        speedV.setTextSize(11f); speedV.setText("--"); r2.addView(speedV);
        c.addView(r2);

        return c;
    }

    private LinearLayout row(int w, int h) {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.HORIZONTAL);
        l.setLayoutParams(new LinearLayout.LayoutParams(w, h));
        return l;
    }

    private void updateProgressView(LinearLayout v, long loaded, long total, float speed) {
        int pct = (total > 0) ? (int) Math.min(99, loaded * 100L / total) : 0;
        TextView pctV   = v.findViewWithTag("pct");
        ProgressBar pb  = v.findViewWithTag("bar");
        TextView sizeV  = v.findViewWithTag("size");
        TextView speedV = v.findViewWithTag("speed");
        if (pctV  != null) pctV.setText(pct + "%");
        if (pb    != null) pb.setProgress(pct * 100);
        if (sizeV != null)
            sizeV.setText(total > 0 ? formatSize(loaded) + " / " + formatSize(total) : formatSize(loaded));
        if (speedV != null && speed > 0) speedV.setText(formatSpeed(speed));
    }

    // =====================================================================
    //  CHAT
    // =====================================================================
    private void doSendChatMessage() {
        if (!serverRunning) { showAppMessage("Start the server first", true); return; }
        final String msg = inputChatMessage.getText().toString()
                .replace("\r\n", "\n").replace("\r", "\n");
        if (msg.trim().isEmpty()) return;
        inputChatMessage.setText("");
        inputChatMessage.clearFocus();
        hideKeyboard(inputChatMessage);
        String u = inputUsername.getText().toString().trim();
        if (u.length() > 50) u = u.substring(0, 50);
        final String username = u;

        // Optimistic UI: show immediately instead of waiting on the broadcast
        // round-trip. The live WS echo for this exact message gets skipped
        // once it arrives (see the chat_message handling in dispatch()).
        final String fingerprint = username + "\u0001" + msg;
        pendingOwnMessages.add(fingerprint);
        java.text.SimpleDateFormat fmt = new java.text.SimpleDateFormat("HH:mm", Locale.US);
        String nowJson = "{\"username\":\"" + escapeJson(username) +
                "\",\"message\":\"" + escapeJson(msg) +
                "\",\"time\":\"" + escapeJson(fmt.format(new java.util.Date())) + "\"}";
        appendChatMessage(nowJson);

        new Thread(new Runnable() {
            public void run() {
                // Directly in-process now — postChatMessage() does its own
                // file write + broadcast; previously this went out over
                // 127.0.0.1 as a full HTTP(S) request to reach code running
                // in this exact same process.
                boolean ok = server != null && server.postChatMessage(username, msg);
                if (!ok) {
                    pendingOwnMessages.remove(fingerprint);
                    showAppMessage("Send failed", true);
                }
            }
        }).start();
    }

    private void appendChatMessage(String json) {
        final String username = extractJsonStr(json, "username");
        final String message  = extractJsonStr(json, "message");
        final String time     = extractJsonStr(json, "time");
        if (message == null || message.trim().isEmpty()) return;

        // Card container matching the web UI
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xFF14181E);
        bg.setCornerRadius(dpToPx(8));
        bg.setStroke(dpToPx(1), 0x2600D2FF);
        card.setBackground(bg);
        card.setPadding(dpToPx(10), dpToPx(8), dpToPx(10), dpToPx(8));
        LinearLayout.LayoutParams cardLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        cardLp.bottomMargin = dpToPx(6);
        card.setLayoutParams(cardLp);

        // Header row: username on left, readable timestamp on right
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setLayoutParams(new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT));

        TextView userTv = new TextView(this);
        userTv.setLayoutParams(new LinearLayout.LayoutParams(
                0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        userTv.setTextSize(12f);
        userTv.setTypeface(null, Typeface.BOLD);
        if (username != null && !username.isEmpty()) {
            userTv.setText(username);
            userTv.setTextColor(0xFFFF9D2E);
        } else {
            userTv.setText("Anon");
            userTv.setTextColor(0xFF8A94A0);
        }
        header.addView(userTv);

        if (time != null && !time.isEmpty()) {
            TextView timeTv = new TextView(this);
            timeTv.setText(time);
            timeTv.setTextSize(11f);
            timeTv.setTextColor(0xFF7A8694);
            header.addView(timeTv);
        }
        card.addView(header);

        // Multi-line message body (preserves newlines & indentation)
        TextView bodyTv = new TextView(this);
        bodyTv.setText(message);
        bodyTv.setTextColor(0xFFE4EEF2);
        bodyTv.setTextSize(13.5f);
        bodyTv.setLineSpacing(dpToPx(2), 1.15f);
        LinearLayout.LayoutParams bodyLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        bodyLp.topMargin = dpToPx(4);
        bodyTv.setLayoutParams(bodyLp);
        card.addView(bodyTv);

        // Tap card to copy pure message content (no username prefix)
        card.setClickable(true);
        card.setOnClickListener(new View.OnClickListener() {
            public void onClick(View v) {
                ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
                cm.setPrimaryClip(ClipData.newPlainText("chat", message));
                showAppMessage("Copied!");
            }
        });

        chatMessages.addView(card);
        while (chatMessages.getChildCount() > 200) chatMessages.removeViewAt(0);
        chatScrollView.post(new Runnable() {
            public void run() { chatScrollView.fullScroll(View.FOCUS_DOWN); }
        });
    }

    // =====================================================================
    //  FILES
    // =====================================================================
    private void pickFiles() {
        Intent i = new Intent(Intent.ACTION_GET_CONTENT);
        i.setType("*/*"); i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        startActivityForResult(i, REQ_PICK_FILE);
    }

    @Override
    protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == REQ_PICK_FILE && res == RESULT_OK && data != null) {
            List<Uri> uris = new ArrayList<>();
            ClipData cd = data.getClipData();
            if (cd != null) for (int i = 0; i < cd.getItemCount(); i++) uris.add(cd.getItemAt(i).getUri());
            else if (data.getData() != null) uris.add(data.getData());
            for (final Uri u : uris) {
                new Thread(new Runnable() {
                    public void run() {
                        addFileFromUri(u);
                        runOnUiThread(new Runnable() {
                            public void run() { refreshFileList(); notifyServerFileAdded(); }
                        });
                    }
                }).start();
            }
        } else if (req == REQ_SAVE_FILE && res == RESULT_OK && data != null && pendingSaveFile != null) {
            Uri dest = data.getData();
            if (dest != null) {
                try { saveFileToUri(pendingSaveFile, dest); }
                catch (Exception e) { showAppMessage("Save failed", true); }
            }
            pendingSaveFile = null;
        }
    }

    private void addFileFromUri(Uri uri) {
        String registeredName = null; // set once this copy is announced as "uploading" to the site
        File tmpToClean = null;
        try {
            String displayName = null; long fileSize = 0;
            Cursor c = getContentResolver().query(uri, null, null, null, null);
            if (c != null) {
                int ni = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                int si = c.getColumnIndex(OpenableColumns.SIZE);
                if (c.moveToFirst()) {
                    if (ni >= 0) displayName = c.getString(ni);
                    if (si >= 0 && !c.isNull(si)) fileSize = c.getLong(si);
                }
                c.close();
            }
            if (displayName == null) displayName = "file_" + System.currentTimeMillis();

            // Deduplicate against final name
            File outFile = new File(cacheDir, displayName);
            if (outFile.exists()) {
                String base = displayName, ext = "";
                int dot = base.lastIndexOf('.');
                if (dot > 0) { ext = base.substring(dot); base = base.substring(0, dot); }
                int n = 1;
                do { displayName = base + "_(" + n + ")" + ext;
                     outFile = new File(cacheDir, displayName); n++; }
                while (outFile.exists());
            }

            File tmpFile = new File(cacheDir, displayName + ".emws_tmp");
            final String fname = displayName;
            final long   fsize = fileSize;
            final long   INTV  = 262144L;

            tmpToClean = tmpFile;
            if (serverRunning)
                SSEManager.getInstance().broadcast("upload_progress",
                        buildProgressJson(fname, 0, fsize, false));

            InputStream  is = getContentResolver().openInputStream(uri);
            FileOutputStream os = new FileOutputStream(tmpFile);
            // Announce it AFTER the temp file exists, so the site never lists an
            // entry it can't actually open. Small files finish before anyone
            // could click download, so only larger/unknown sizes are announced.
            if (serverRunning && server != null && (fsize <= 0 || fsize > 524288)) {
                server.markUploadStarted(fname);
                registeredName = fname;
            }
            byte[] buf = new byte[524288]; int len; // 512 KB for max throughput
            long written = 0, lastBC = 0;
            while ((len = is.read(buf)) != -1) {
                os.write(buf, 0, len); written += len;
                if (serverRunning && written - lastBC >= INTV) {
                    lastBC = written;
                    final long w = written;
                    SSEManager.getInstance().broadcast("upload_progress",
                            buildProgressJson(fname, w, fsize > 0 ? fsize : w, false));
                }
            }
            is.close(); os.close();

            // Rename temp -> final
            tmpFile.renameTo(outFile);
            // Only now — a download following the temp file ends cleanly on this.
            if (registeredName != null && server != null) server.markUploadFinished(registeredName, true);
            registeredName = null;

            final long total = written;
            if (serverRunning)
                SSEManager.getInstance().broadcast("upload_progress",
                        buildProgressJson(fname, total, total, true));

        } catch (Exception e) {
            // A failed copy must not leave the site thinking it's still arriving
            // (a download following it would wait on a file that's never finishing).
            if (registeredName != null && server != null) server.markUploadFinished(registeredName, false);
            if (tmpToClean != null) tmpToClean.delete();
            showAppMessage("Failed to add file", true);
        }
    }

    private String buildProgressJson(String f, long l, long t, boolean done) {
        return "{\"filename\":\"" + escapeJson(f) + "\",\"loaded\":" + l
                + ",\"total\":" + t + ",\"done\":" + done + "}";
    }

    private void notifyServerFileAdded() {
        if (!serverRunning) return;
        // broadcast() is already non-blocking and dispatches to each SSE
        // client on its own thread — no need for an HTTP round-trip to this
        // app's own server just to reach a method call away.
        SSEManager.getInstance().broadcast("file_added", "{}");
    }

    private void deleteFile(final File f) {
        f.delete();
        if (serverRunning) {
            SSEManager.getInstance().broadcast("file_deleted", "{}");
        }
        refreshFileList();
    }

    private void refreshFileList() {
        fileListContainer.removeAllViews();
        File[] files = cacheDir.listFiles();
        if (files == null || files.length == 0) {
            TextView empty = new TextView(this);
            empty.setText("No files shared yet.");
            empty.setTextColor(0xff555555);
            empty.setPadding(0, dpToPx(8), 0, dpToPx(8));
            fileListContainer.addView(empty); return;
        }
        Arrays.sort(files, new Comparator<File>() {
            public int compare(File a, File b) { return Long.compare(a.lastModified(), b.lastModified()); }
        });
        int rowIndex = 0;
        for (final File f : files) {
            if (!f.isFile()) continue;
            if (f.getName().endsWith(".emws_tmp")) continue; // hide while uploading
            View row = LayoutInflater.from(this).inflate(R.layout.item_file_row, null);
            row.setBackgroundResource(
                    (rowIndex++ % 2 == 0) ? R.drawable.file_row_bg : R.drawable.file_row_bg_alt);
            ((TextView) row.findViewById(R.id.file_name)).setText(truncateFilename(f.getName()));
            ((TextView) row.findViewById(R.id.file_size)).setText(formatSize(f.length()));
            row.findViewById(R.id.btn_save).setOnClickListener(new View.OnClickListener() {
                public void onClick(View v) {
                    pendingSaveFile = f;
                    Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                    i.addCategory(Intent.CATEGORY_OPENABLE);
                    i.setType("*/*"); i.putExtra(Intent.EXTRA_TITLE, f.getName());
                    startActivityForResult(i, REQ_SAVE_FILE);
                }
            });
            row.findViewById(R.id.btn_delete).setOnClickListener(new View.OnClickListener() {
                public void onClick(View v) { deleteFile(f); }
            });
            fileListContainer.addView(row);
        }
    }

    private void saveFileToUri(File src, Uri dest) throws IOException {
        OutputStream out = getContentResolver().openOutputStream(dest, "w");
        FileInputStream in = new FileInputStream(src);
        byte[] buf = new byte[65536]; int len;
        while ((len = in.read(buf)) != -1) out.write(buf, 0, len);
        in.close(); out.close();
    }

    // =====================================================================
    //  NOTIFICATION
    // =====================================================================
    private void showAppMessage(final String msg) { showAppMessage(msg, false); }
    private void showAppMessage(final String msg, final boolean error) {
        if (Looper.myLooper() != Looper.getMainLooper()) {
            handler.post(new Runnable() { public void run() { showAppMessage(msg, error); } });
            return;
        }
        appNotification.setText(msg);
        appNotification.setBackgroundColor(error ? 0x18ff003c : 0x1800d2ff);
        appNotification.setTextColor(error ? 0xffff4444 : 0xff00d2ff);
        appNotification.setVisibility(View.VISIBLE);
        notifHandler.removeCallbacks(hideNotif);
        notifHandler.postDelayed(hideNotif, 2500);
    }

    private void copyUrlToClipboard(final TextView urlView) {
        Object tag = urlView.getTag();
        String url = tag != null ? tag.toString() : urlView.getText().toString();
        if (url.isEmpty()) return;

        ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        cm.setPrimaryClip(ClipData.newPlainText("URL", url));

        final CharSequence original = urlView.getText();
        urlView.setText("COPIED!");
        urlView.postDelayed(new Runnable() {
            public void run() { urlView.setText(original); }
        }, 1200);
    }

    private void togglePwdVisibility() {
        if (inputPassword.getTransformationMethod() instanceof PasswordTransformationMethod)
            inputPassword.setTransformationMethod(null);
        else
            inputPassword.setTransformationMethod(PasswordTransformationMethod.getInstance());
        inputPassword.setSelection(inputPassword.getText().length());
    }

    // =====================================================================
    //  MISC HELPERS
    // =====================================================================
    private static String extractJsonStr(String json, String key) {
        if (json == null || json.isEmpty()) return "";
        String search = "\"" + key + "\":\"";
        int start = json.indexOf(search);
        if (start < 0) return "";
        start += search.length();
        StringBuilder sb = new StringBuilder();
        int i = start;
        while (i < json.length()) {
            char ch = json.charAt(i);
            if (ch == '\\' && i + 1 < json.length()) {
                char nx = json.charAt(i + 1);
                if (nx == '"')  { sb.append('"');  i += 2; continue; }
                if (nx == '\\') { sb.append('\\'); i += 2; continue; }
                if (nx == '/')  { sb.append('/');  i += 2; continue; }
                if (nx == 'n')  { sb.append('\n'); i += 2; continue; }
                if (nx == 'r')  { sb.append('\r'); i += 2; continue; }
                if (nx == 't')  { sb.append('\t'); i += 2; continue; }
                if (nx == 'b')  { sb.append('\b'); i += 2; continue; }
                if (nx == 'f')  { sb.append('\f'); i += 2; continue; }
                if (nx == 'u' && i + 5 < json.length()) {
                    try {
                        sb.append((char) Integer.parseInt(json.substring(i + 2, i + 6), 16));
                        i += 6; continue;
                    } catch (NumberFormatException ignored) {}
                }
            }
            if (ch == '"') break;
            sb.append(ch); i++;
        }
        return sb.toString();
    }

    /** Splits the flat JSON-object array found under "messages" into individual object strings. */
    private static List<String> extractJsonArray(String json, String key) {
        List<String> out = new ArrayList<String>();
        String marker = "\"" + key + "\":[";
        int start = json.indexOf(marker);
        if (start < 0) return out;
        start += marker.length();

        int depth = 0, objStart = -1;
        boolean inStr = false, esc = false;
        for (int i = start; i < json.length(); i++) {
            char c = json.charAt(i);
            if (esc) { esc = false; continue; }
            if (c == '\\' && inStr) { esc = true; continue; }
            if (c == '"') { inStr = !inStr; continue; }
            if (inStr) continue;
            if (c == '{') { if (depth == 0) objStart = i; depth++; }
            else if (c == '}') {
                depth--;
                if (depth == 0 && objStart >= 0) { out.add(json.substring(objStart, i + 1)); objStart = -1; }
            } else if (c == ']' && depth == 0) {
                break; // end of the array
            }
        }
        return out;
    }

    /**
     * Catches up on any chat messages missed while disconnected. The app
     * previously had no history mechanism at all — it only ever showed
     * messages that arrived live over the WebSocket, so any disconnect
     * (including a crash) silently dropped messages from view forever.
     * Called after every successful WS (re)connect, including the first one.
     */
    private void fetchChatHistory() {
        if (server == null) return;
        try {
            // Directly in-process now — same JSON shape the HTTP endpoint
            // returns, just without a round-trip through 127.0.0.1 to reach
            // code running in this exact same process.
            String json = server.getChatHistoryJson(chatOffset);

            final List<String> msgs = extractJsonArray(json, "messages");
            if (!msgs.isEmpty()) {
                handler.post(new Runnable() {
                    public void run() { for (String m : msgs) renderIncomingChatMessage(m); }
                });
            }
            chatOffset = (int) parseLong(json, "total");
        } catch (Exception ignored) {
            // Best-effort resync — a failure here just means we try again on
            // the next reconnect; nothing worth surfacing to the user for a
            // background catch-up fetch.
        }
    }

    private static long parseLong(String json, String key) {
        String search = "\"" + key + "\":";
        int s = json.indexOf(search);
        if (s < 0) return 0;
        s += search.length();
        int e = s;
        while (e < json.length() && (Character.isDigit(json.charAt(e)) || json.charAt(e) == '-')) e++;
        try { return Long.parseLong(json.substring(s, e)); } catch (Exception ex) { return 0; }
    }

    private static String escapeJson(String s) {
        if (s == null) return "";
        StringBuilder sb = new StringBuilder(s.length() + 16);
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '\\': sb.append("\\\\"); break;
                case '"':  sb.append("\\\""); break;
                case '\n': sb.append("\\n");  break;
                case '\r': sb.append("\\r");  break;
                case '\t': sb.append("\\t");  break;
                case '\b': sb.append("\\b");  break;
                case '\f': sb.append("\\f");  break;
                default:
                    if (c < 0x20) {
                        sb.append(String.format(Locale.US, "\\u%04x", (int) c));
                    } else {
                        sb.append(c);
                    }
            }
        }
        return sb.toString();
    }

    private String truncateFilename(String name) {
        if (name.length() <= 15) return name;
        int dot = name.lastIndexOf('.');
        if (dot < 0) return name.substring(0, 8) + "\u2026" + name.substring(name.length() - 4);
        String ext = name.substring(dot), base = name.substring(0, dot);
        if (base.length() <= 8) return name;
        return base.substring(0, 6) + "\u2026" + base.substring(base.length() - 4) + ext;
    }

    private String formatSize(long bytes) {
        if (bytes < 1024) return bytes + " B";
        int exp = (int)(Math.log(bytes) / Math.log(1024));
        return String.format("%.1f %sB", bytes / Math.pow(1024, exp), "KMGTPE".charAt(exp - 1));
    }

    private String formatSpeed(float bps) {
        if (bps < 1024f)    return String.format("%.0f B/s", bps);
        if (bps < 1048576f) return String.format("%.1f KB/s", bps / 1024f);
        return String.format("%.1f MB/s", bps / 1048576f);
    }

    private int dpToPx(int dp) {
        return Math.round(dp * getResources().getDisplayMetrics().density);
    }

    @Override
    protected void onPause() {
        super.onPause();
        prefs.edit()
             .putString("password", inputPassword.getText().toString())
             .putString("port", inputPort.getText().toString().trim())
             .putString("chat_username", inputUsername.getText().toString().trim())
             .apply();
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        if (serverRunning) stopServer();
        unregisterNetworkWatcher();
        handler.removeCallbacksAndMessages(null);
        notifHandler.removeCallbacksAndMessages(null);
    }
}
