package com.FC.EmWebShare;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Rect;
import android.os.Build;
import android.view.View;
import android.view.WindowInsets;
import android.net.Uri;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.OpenableColumns;
import java.io.IOException;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.SocketException;
import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.ArrayDeque;
import java.util.HashSet;

public final class ShareActivity extends NativeActivity {
    static { System.loadLibrary("emwebshare"); }
    // The native side receives the Application as its JNI context, not this
    // Activity, and cannot load app classes from its worker threads, so the
    // live Activity is handed over directly.
    private static native void setActivity(ShareActivity activity);
    private static native void documentResult(int descriptor, String name);
    private static native void documentsFinished();
    private static native void safeInsetsChanged(int left, int top, int right, int bottom);
    private static final int FILES = 41, FOLDER = 42, SAVE = 43;
    private int hosts, peers;
    private boolean visible;

    public void changeSessionCount(boolean host, int delta) {
        runOnUiThread(() -> {
            if (isDestroyed() || isFinishing()) return;
            if (host) hosts += delta; else peers += delta;
            syncSharingService();
        });
    }

    private void syncSharingService() {
        try {
            SharingService.update(this, hosts > 0, peers, visible);
        } catch (IllegalStateException | SecurityException unavailable) {
            if (visible) toast("Android could not keep this session in the foreground");
        }
        if (visible && hosts + peers > 0 && Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED
                && !getPreferences(MODE_PRIVATE).getBoolean("notificationAsked", false)) {
            getPreferences(MODE_PRIVATE).edit().putBoolean("notificationAsked", true).apply();
            requestPermissions(new String[]{android.Manifest.permission.POST_NOTIFICATIONS}, 44);
        }
    }

    @Override protected void onStart() {
        super.onStart();
        setActivity(this);
        visible = true;
        syncSharingService();
    }

    @Override protected void onStop() {
        visible = false;
        super.onStop();
    }

    @Override protected void onDestroy() {
        visible = false;
        SharingService.update(this, false, 0, false);
        super.onDestroy();
        // Native sessions may still close during teardown; release afterwards.
        setActivity(null);
    }

    @Override protected void onCreate(android.os.Bundle savedState) {
        super.onCreate(savedState);
        View decor = getWindow().getDecorView();
        // Edge-to-edge windows can receive new insets without changing surface size.
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            updateSafeInsets(view, insets);
            return view.onApplyWindowInsets(insets);
        });
        decor.requestApplyInsets();
    }

    @Override public void onGlobalLayout() {
        super.onGlobalLayout();
        View decor = getWindow().getDecorView();
        WindowInsets insets = decor.getRootWindowInsets();
        if (insets != null) updateSafeInsets(decor, insets);
    }

    private static void updateSafeInsets(View decor, WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= 30) {
            android.graphics.Insets safe = insets.getInsets(WindowInsets.Type.systemBars()
                    | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            safeInsetsChanged(safe.left, safe.top, safe.right, safe.bottom);
        } else {
            // The visible frame is in screen coordinates; egui draws in window coordinates.
            Rect visible = new Rect();
            decor.getWindowVisibleDisplayFrame(visible);
            int[] origin = new int[2];
            decor.getLocationOnScreen(origin);
            int left = Math.max(insets.getSystemWindowInsetLeft(), visible.left - origin[0]);
            int top = Math.max(insets.getSystemWindowInsetTop(), visible.top - origin[1]);
            int right = Math.max(insets.getSystemWindowInsetRight(), origin[0] + decor.getWidth() - visible.right);
            int bottom = Math.max(insets.getSystemWindowInsetBottom(), origin[1] + decor.getHeight() - visible.bottom);
            if (Build.VERSION.SDK_INT >= 28 && insets.getDisplayCutout() != null) {
                android.view.DisplayCutout cutout = insets.getDisplayCutout();
                left = Math.max(left, cutout.getSafeInsetLeft());
                top = Math.max(top, cutout.getSafeInsetTop());
                right = Math.max(right, cutout.getSafeInsetRight());
                bottom = Math.max(bottom, cutout.getSafeInsetBottom());
            }
            safeInsetsChanged(left, top, right, bottom);
        }
    }

    public void copyShareText(String text) {
        runOnUiThread(() -> {
            ClipboardManager clipboard = getSystemService(ClipboardManager.class);
            try {
                clipboard.setPrimaryClip(ClipData.newPlainText("EMWebShare", text));
                if (android.os.Build.VERSION.SDK_INT < 33) toast("Copied to clipboard");
            } catch (RuntimeException error) { toast("Could not copy to clipboard"); }
        });
    }

    public String pasteShareText() {
        ClipboardManager clipboard = getSystemService(ClipboardManager.class);
        ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) return null;
        CharSequence text = clip.getItemAt(0).getText();
        return text == null ? null : text.toString();
    }

    public String deviceName() {
        return Build.MODEL != null && !Build.MODEL.isEmpty() ? Build.MODEL : "Android";
    }

    private void toast(String message) {
        android.widget.Toast.makeText(this, message, android.widget.Toast.LENGTH_SHORT).show();
    }

    private static void addAddress(LinkedHashSet<String> addresses, InetAddress ip) {
        if (ip instanceof Inet4Address && !ip.isLoopbackAddress() && !ip.isAnyLocalAddress()) {
            addresses.add(ip.getHostAddress());
        }
    }

    public String lanAddresses() {
        LinkedHashSet<String> addresses = new LinkedHashSet<>();
        ConnectivityManager manager = getSystemService(ConnectivityManager.class);
        for (Network network : manager.getAllNetworks()) {
            NetworkCapabilities caps = manager.getNetworkCapabilities(network);
            if (caps == null || !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) continue;
            if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                    && !caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) continue;
            LinkProperties link = manager.getLinkProperties(network);
            if (link != null) for (LinkAddress item : link.getLinkAddresses()) addAddress(addresses, item.getAddress());
        }
        // A tethering interface need not appear as a client network in ConnectivityManager.
        try {
            for (NetworkInterface iface : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!iface.getName().matches("(wlan|wifi|eth|ap|swlan|rndis)\\d+") || !iface.isUp()) continue;
                for (InetAddress ip : Collections.list(iface.getInetAddresses())) addAddress(addresses, ip);
            }
        } catch (SocketException ignored) { /* Use the addresses supplied by ConnectivityManager. */ }
        return android.text.TextUtils.join("\n", addresses);
    }

    public void pickDocument(int kind, String name) {
        runOnUiThread(() -> {
            int request = FILES + kind;
            Intent intent;
            if (request == FOLDER) {
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            } else {
                intent = new Intent(request == SAVE ? Intent.ACTION_CREATE_DOCUMENT : Intent.ACTION_OPEN_DOCUMENT);
                intent.addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
                if (request == SAVE) intent.putExtra(Intent.EXTRA_TITLE, name);
                else intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            }
            try { startActivityForResult(intent, request); }
            catch (RuntimeException error) { documentResult(-2, ""); documentsFinished(); }
        });
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request < FILES || request > SAVE) return;
        if (result != RESULT_OK || data == null) { documentsFinished(); return; }
        new Thread(() -> {
            try {
                Uri uri = data.getData();
                ClipData items = data.getClipData();
                if (request == FILES && items != null) {
                    for (int i = 0; i < items.getItemCount(); i++) {
                        sendDocument(items.getItemAt(i).getUri(), null, false);
                    }
                } else if (uri != null) {
                    if (request == FOLDER) importTree(uri);
                    else sendDocument(uri, null, request == SAVE);
                }
            } catch (RuntimeException error) { documentResult(-2, ""); }
            finally { documentsFinished(); }
        }, "document-import").start();
    }

    private void importTree(Uri tree) {
        ArrayDeque<String> directories = new ArrayDeque<>();
        HashSet<String> visited = new HashSet<>();
        directories.add(DocumentsContract.getTreeDocumentId(tree));
        String[] columns = {Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE};
        while (!directories.isEmpty()) {
            String parent = directories.removeLast();
            if (!visited.add(parent)) continue;
            Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parent);
            try (Cursor rows = getContentResolver().query(children, columns, null, null, null)) {
                if (rows == null) { documentResult(-2, ""); continue; }
                while (rows.moveToNext()) {
                    String id = rows.getString(0);
                    if (Document.MIME_TYPE_DIR.equals(rows.getString(2))) directories.add(id);
                    else sendDocument(DocumentsContract.buildDocumentUriUsingTree(tree, id), rows.getString(1), false);
                }
            } catch (RuntimeException error) { documentResult(-2, ""); }
        }
    }

    private void sendDocument(Uri uri, String name, boolean save) {
        try (ParcelFileDescriptor file = getContentResolver().openFileDescriptor(uri, save ? "wt" : "r")) {
            if (file == null) { documentResult(-2, ""); return; }
            if (!save && name == null) {
                try (Cursor row = getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
                    if (row != null && row.moveToFirst()) name = row.getString(0);
                }
            }
            documentResult(file.detachFd(), name != null ? name : "file");
        } catch (IOException | RuntimeException error) { documentResult(-2, ""); }
    }
}
