package com.FC.EmWebShare;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.os.Build;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.KeyEvent;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.view.inputmethod.TextAttribute;
import android.text.InputType;
import android.widget.FrameLayout;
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
    private static native void storageResult(String path);
    private static native void safeInsetsChanged(int left, int top, int right, int bottom);
    private static native void animationsChanged(boolean enabled);
    private static native void nightModeChanged(boolean night);
    private static native void reportNotice(String message);
    private static native void keyboardEdit(long activation, int action, String text, int before, int after);
    private static native void imeHiddenBySystem();
    private static final int FILES = 41, FOLDER = 42, SAVE = 43;
    private static final int STORAGE_ACCESS = 45, STORAGE_TREE = 46, STORAGE_PERMISSION = 47;
    private static final int INSERT_TEXT = 0, START_COMPOSITION = 1, UPDATE_COMPOSITION = 2,
            COMMIT_COMPOSITION = 3, DELETE_TEXT = 5, SELECT_ALL = 6, COPY_TEXT = 7,
            CUT_TEXT = 8, ENTER = 9, PASTE_TEXT = 10,
            MOVE_LEFT = 11, MOVE_RIGHT = 12, MOVE_UP = 13, MOVE_DOWN = 14,
            MOVE_START = 15, MOVE_END = 16;
    private int hosts, peers;
    private boolean visible;
    private KeyboardView keyboard;

    public void changeSessionCount(boolean host, int delta) {
        runOnUiThread(() -> {
            if (isDestroyed() || isFinishing()) return;
            if (host) hosts += delta; else peers += delta;
            syncSharingService();
        });
    }

    private void syncSharingService() {
        // Keep the screen on while a room is active and the app is in front,
        // so a transfer does not stall because the display slept. Cleared when
        // the last session ends or the app goes behind, so the battery is spared.
        if (getWindow() != null) {
            boolean stayAwake = hosts + peers > 0 && visible;
            if (stayAwake) {
                getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            } else {
                getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
        }
        try {
            SharingService.update(this, hosts > 0, peers, visible);
        } catch (IllegalStateException | SecurityException unavailable) {
            if (visible) reportNotice("Android could not keep this session in the foreground");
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
        keyboard.resumePendingShow();
        syncSharingService();
    }

    @Override protected void onStop() {
        visible = false;
        // Keep the request: returning to a focused field should restore the
        // keyboard without needing another tap.
        keyboard.pauseShow();
        super.onStop();
    }

    private void reportNightMode() {
        int mode = getResources().getConfiguration().uiMode
                & android.content.res.Configuration.UI_MODE_NIGHT_MASK;
        nightModeChanged(mode == android.content.res.Configuration.UI_MODE_NIGHT_YES);
    }

    @Override public void onConfigurationChanged(android.content.res.Configuration config) {
        super.onConfigurationChanged(config);
        reportNightMode();
    }

    @Override protected void onResume() {
        super.onResume();
        reportNightMode();
        // Returning from Accessibility settings must update egui as well.
        boolean enabled = Build.VERSION.SDK_INT >= 26
                ? android.animation.ValueAnimator.areAnimatorsEnabled()
                : android.provider.Settings.Global.getFloat(getContentResolver(),
                        android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f;
        animationsChanged(enabled);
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
        if (Build.VERSION.SDK_INT >= 30) {
            // egui already lays out around IME insets. Keep the native GL
            // surface at the window size when Android shows the keyboard.
            if (Build.VERSION.SDK_INT < 35) enableLegacyEdgeToEdge();
            getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING);
        }
        keyboard = new KeyboardView();
        addContentView(keyboard, new FrameLayout.LayoutParams(1, 1));
        View decor = getWindow().getDecorView();
        // Edge-to-edge windows can receive new insets without changing surface size.
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            updateSafeInsets(view, insets);
            return view.onApplyWindowInsets(insets);
        });
        decor.requestApplyInsets();
    }

    // Android 15 enforces edge-to-edge for our target SDK. Android 11–14
    // need an explicit opt-in so egui can apply the insets itself.
    @SuppressWarnings("deprecation")
    private void enableLegacyEdgeToEdge() {
        getWindow().setDecorFitsSystemWindows(false);
    }

    // NativeActivity's surface has no text InputConnection. Keep the egui
    // field visible and use this view only as the keyboard's editor endpoint.
    public void setKeyboardField(long activation, boolean password, boolean multiline, boolean reopen) {
        runOnUiThread(() -> {
            if (keyboard == null || isDestroyed() || isFinishing()) return;
            InputMethodManager manager = getSystemService(InputMethodManager.class);
            if (manager == null) return;
            boolean changed = keyboard.activation != activation;
            keyboard.activation = activation;
            keyboard.password = password;
            keyboard.multiline = multiline;
            if (activation == 0) {
                keyboard.imeWasVisible = false;
                keyboard.cancelShow();
                keyboard.restartPending = false;
                if (keyboard.getWindowToken() != null) {
                    manager.hideSoftInputFromWindow(keyboard.getWindowToken(), 0);
                }
                if (Build.VERSION.SDK_INT >= 30 && getWindow().getInsetsController() != null) {
                    // hideSoftInputFromWindow is ignored when Android no longer
                    // considers this view the served editor.
                    getWindow().getInsetsController().hide(WindowInsets.Type.ime());
                }
                // A focused view cannot become unfocusable; clear it first or
                // Android keeps the stale editor and stops moving focus.
                keyboard.clearFocus();
                keyboard.setFocusable(false);
            } else if (changed || reopen) {
                // The same Android View serves different egui fields, so the
                // input method must rebuild its editor with the new text flags
                // (password, multiline). restartInput is a no-op until Android
                // is actually serving this view.
                if (changed) keyboard.restartPending = true;
            }
            // Always make sure the view holds focus while a field is active:
            // egui can hand the same field over again after a layout shift, and
            // Android may have moved focus away in between.
            if (activation != 0) {
                // Both flags are needed: in touch mode Android ignores
                // requestFocus() for a view that is only focusable outside it.
                keyboard.setFocusable(true);
                keyboard.setFocusableInTouchMode(true);
                if (!keyboard.hasFocus()) keyboard.requestFocus(View.FOCUS_DOWN);
                if (changed || reopen) keyboard.scheduleShow();
            }
        });
    }

    private final class KeyboardView extends View {
        long activation;
        boolean password, multiline;
        private boolean showPending, restartPending;
        private boolean imeWasVisible;
        private int showRetries;
        private final Runnable showIme = this::showImeWhenFocused;

        KeyboardView() {
            super(ShareActivity.this);
            setFocusable(false);
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void scheduleShow() {
            showPending = true;
            showRetries = 12;
            removeCallbacks(showIme);
            post(showIme);
        }

        void cancelShow() {
            showPending = false;
            removeCallbacks(showIme);
        }

        void pauseShow() {
            removeCallbacks(showIme);
        }

        void resumePendingShow() {
            if (showPending && hasWindowFocus()) scheduleShow();
        }

        @Override public boolean onKeyPreIme(int keyCode, KeyEvent event) {
            // NativeActivity can consume shortcuts before onKeyDown. Handle
            // them here while this editor owns focus.
            if (activation != 0 && clipboardAction(event) != 0) return forwardKey(event);
            return super.onKeyPreIme(keyCode, event);
        }

        private int clipboardAction(KeyEvent event) {
            int key = event.getKeyCode();
            boolean ctrl = event.isCtrlPressed() && !event.isAltPressed();
            if (key == KeyEvent.KEYCODE_PASTE || (ctrl && key == KeyEvent.KEYCODE_V)
                    || (key == KeyEvent.KEYCODE_INSERT && event.isShiftPressed())) return android.R.id.paste;
            if (key == KeyEvent.KEYCODE_COPY || (ctrl && key == KeyEvent.KEYCODE_C)) return android.R.id.copy;
            if (key == KeyEvent.KEYCODE_CUT || (ctrl && key == KeyEvent.KEYCODE_X)) return android.R.id.cut;
            if (ctrl && key == KeyEvent.KEYCODE_A) return android.R.id.selectAll;
            return 0;
        }

        /**
         * Hardware key events (a Bluetooth keyboard, `adb input text`, or a
         * keyboard that only emits key events) go to the focused view, not
         * through the input connection. Without this the field stays inert.
         */
        @Override public boolean onKeyDown(int keyCode, KeyEvent event) {
            return forwardKey(event) || super.onKeyDown(keyCode, event);
        }

        @Override public boolean onKeyMultiple(int keyCode, int repeatCount, KeyEvent event) {
            return forwardKey(event) || super.onKeyMultiple(keyCode, repeatCount, event);
        }

        @Override public boolean onKeyUp(int keyCode, KeyEvent event) {
            // A handled key must not also reach NativeActivity's input queue.
            return activation != 0 && keyEditsText(event) && forwardKey(event);
        }

        /** Does this key produce or remove text in the egui field? */
        private boolean keyEditsText(KeyEvent event) {
            int key = event.getKeyCode();
            if (clipboardAction(event) != 0
                    || key == KeyEvent.KEYCODE_DEL
                    || key == KeyEvent.KEYCODE_FORWARD_DEL
                    || key == KeyEvent.KEYCODE_ENTER
                    || key == KeyEvent.KEYCODE_DPAD_LEFT
                    || key == KeyEvent.KEYCODE_DPAD_RIGHT
                    || key == KeyEvent.KEYCODE_DPAD_UP
                    || key == KeyEvent.KEYCODE_DPAD_DOWN
                    || key == KeyEvent.KEYCODE_MOVE_HOME
                    || key == KeyEvent.KEYCODE_MOVE_END) {
                return true;
            }
            int codePoint = event.getUnicodeChar();
            return !event.isCtrlPressed() && !event.isMetaPressed()
                    && codePoint > 0 && Character.isValidCodePoint(codePoint)
                    && !Character.isISOControl(codePoint);
        }

        // Older input methods can send a string in ACTION_MULTIPLE.
        @SuppressWarnings("deprecation")
        private boolean forwardKey(KeyEvent event) {
            if (activation == 0) return false;
            int key = event.getKeyCode();
            int action = clipboardAction(event);
            if (action != 0) {
                if (event.getAction() == KeyEvent.ACTION_DOWN) {
                    if (action == android.R.id.paste) {
                        String text = pasteShareText();
                        if (text != null && !text.isEmpty()) {
                            keyboardEdit(activation, PASTE_TEXT, text, 0, 0);
                        }
                    } else if (action == android.R.id.selectAll) {
                        keyboardEdit(activation, SELECT_ALL, null, 0, 0);
                    } else if (!password) {
                        keyboardEdit(activation, action == android.R.id.copy ? COPY_TEXT : CUT_TEXT,
                                null, 0, 0);
                    }
                }
                return true;
            }
            if (event.getAction() == KeyEvent.ACTION_UP) return true;
            switch (key) {
                // A focused view would otherwise consume caret movement.
                case KeyEvent.KEYCODE_DPAD_LEFT:
                    keyboardEdit(activation, MOVE_LEFT, null, 0, 0);
                    return true;
                case KeyEvent.KEYCODE_DPAD_RIGHT:
                    keyboardEdit(activation, MOVE_RIGHT, null, 0, 0);
                    return true;
                case KeyEvent.KEYCODE_DPAD_UP:
                    keyboardEdit(activation, MOVE_UP, null, 0, 0);
                    return true;
                case KeyEvent.KEYCODE_DPAD_DOWN:
                    keyboardEdit(activation, MOVE_DOWN, null, 0, 0);
                    return true;
                case KeyEvent.KEYCODE_MOVE_HOME:
                    keyboardEdit(activation, MOVE_START, null, 0, 0);
                    return true;
                case KeyEvent.KEYCODE_MOVE_END:
                    keyboardEdit(activation, MOVE_END, null, 0, 0);
                    return true;
            }
            if (event.getAction() == KeyEvent.ACTION_MULTIPLE) {
                String text = event.getCharacters();
                if (text != null) keyboardEdit(activation, INSERT_TEXT, text, 0, 0);
                return true;
            }
            switch (key) {
                case KeyEvent.KEYCODE_DEL:
                    keyboardEdit(activation, DELETE_TEXT, null, 1, 0);
                    return true;
                case KeyEvent.KEYCODE_FORWARD_DEL:
                    keyboardEdit(activation, DELETE_TEXT, null, 0, 1);
                    return true;
                case KeyEvent.KEYCODE_ENTER:
                    keyboardEdit(activation, ENTER, null, 0, 0);
                    return true;
            }
            int codePoint = event.getUnicodeChar();
            if (!event.isCtrlPressed() && !event.isMetaPressed()
                    && codePoint > 0 && Character.isValidCodePoint(codePoint)
                    && !Character.isISOControl(codePoint)) {
                keyboardEdit(activation, INSERT_TEXT, new String(Character.toChars(codePoint)), 0, 0);
                return true;
            }
            return false;
        }

        @Override public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (focused) resumePendingShow();
        }

        private void showImeWhenFocused() {
            if (!showPending || activation == 0 || !visible || !hasWindowFocus()) return;
            InputMethodManager manager = getSystemService(InputMethodManager.class);
            if (manager != null && (hasFocus() || requestFocus())) {
                if (restartPending) {
                    restartPending = false;
                    manager.restartInput(this);
                }
                if (Build.VERSION.SDK_INT >= 30) {
                    WindowInsets insets = getRootWindowInsets();
                    if (insets != null && insets.isVisible(WindowInsets.Type.ime())) {
                        showPending = false;
                        return;
                    }
                }
                boolean shown = manager.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT);
                if (Build.VERSION.SDK_INT >= 30 && getWindowInsetsController() != null) {
                    // Some IMEs ignore showSoftInput for a view Android has
                    // not finished handing to them yet; ask the window
                    // controller as well so a press-and-hold is not left
                    // without a keyboard.
                    WindowInsets current = getRootWindowInsets();
                    boolean imeVisible = current != null
                            && current.isVisible(WindowInsets.Type.ime());
                    if (!shown || !imeVisible) {
                        getWindowInsetsController().show(WindowInsets.Type.ime());
                    }
                }
                if (shown) {
                    showPending = false;
                    return;
                }
            }
            // The window can have focus before Android starts serving the editor.
            if (showRetries > 0) {
                showRetries--;
                postDelayed(showIme, 50);
            } else {
                showPending = false;
            }
        }

        @Override public boolean onCheckIsTextEditor() { return activation != 0; }

        @Override public InputConnection onCreateInputConnection(EditorInfo info) {
            if (activation == 0) return null;
            restartPending = false;
            boolean passwordField = password;
            info.inputType = InputType.TYPE_CLASS_TEXT;
            info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            if (passwordField) {
                info.inputType |= InputType.TYPE_TEXT_VARIATION_PASSWORD;
                info.imeOptions |= EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;
            }
            if (multiline) info.inputType |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
            info.initialSelStart = info.initialSelEnd = 0;
            return new BaseInputConnection(this, true) {
                private String preedit;

                private boolean edit(int action, String text, int before, int after) {
                    // Always address the view's current activation. Android
                    // can keep using an InputConnection created for an earlier
                    // field after a restart; comparing it with a captured id
                    // made every keystroke vanish in that case. The activation
                    // is only advanced by an actual focus change, so an edit
                    // can never land in a field the user is not looking at.
                    if (activation != 0) keyboardEdit(activation, action, text, before, after);
                    return true;
                }

                @Override public boolean commitText(CharSequence text, int newCursorPosition) {
                    int action = preedit == null ? INSERT_TEXT : COMMIT_COMPOSITION;
                    preedit = null;
                    return edit(action, text.toString(), 0, 0);
                }

                @Override public boolean commitText(CharSequence text, int newCursorPosition,
                        TextAttribute attribute) {
                    return commitText(text, newCursorPosition);
                }

                @Override public boolean setComposingText(CharSequence text, int newCursorPosition) {
                    if (preedit == null) edit(START_COMPOSITION, null, 0, 0);
                    preedit = text.toString();
                    return edit(UPDATE_COMPOSITION, preedit, 0, 0);
                }

                @Override public boolean setComposingText(CharSequence text, int newCursorPosition,
                        TextAttribute attribute) {
                    return setComposingText(text, newCursorPosition);
                }

                @Override public boolean replaceText(int start, int end, CharSequence text,
                        int newCursorPosition, TextAttribute attribute) {
                    // Android 14+ can insert using replaceText instead of commitText.
                    // Android sees the bridge's empty backing buffer; the real selection
                    // lives in egui. Do not apply the edit to BaseInputConnection's buffer.
                    return commitText(text, newCursorPosition);
                }

                @Override public boolean finishComposingText() {
                    // Disabling egui's IME alone leaves the provisional text selected;
                    // the next edit would replace it instead of continuing after it.
                    return preedit == null || commitText(preedit, 1);
                }

                @Override public boolean deleteSurroundingText(int beforeLength, int afterLength) {
                    finishComposingText();
                    return edit(DELETE_TEXT, null, beforeLength, afterLength);
                }

                @Override public boolean deleteSurroundingTextInCodePoints(int beforeLength, int afterLength) {
                    return deleteSurroundingText(beforeLength, afterLength);
                }

                @Override public boolean performContextMenuAction(int id) {
                    if (id == android.R.id.paste || id == android.R.id.pasteAsPlainText) {
                        String text = pasteShareText();
                        if (text == null || text.isEmpty()) return true;
                        if (preedit != null) return commitText(text, 1);
                        return edit(PASTE_TEXT, text, 0, 0);
                    }
                    if (id == android.R.id.selectAll) {
                        finishComposingText();
                        return edit(SELECT_ALL, null, 0, 0);
                    }
                    if (id == android.R.id.copy) return passwordField || edit(COPY_TEXT, null, 0, 0);
                    if (id == android.R.id.cut) return passwordField || edit(CUT_TEXT, null, 0, 0);
                    return super.performContextMenuAction(id);
                }

                // Accept legacy multi-character events alongside commitText.
                @SuppressWarnings("deprecation")
                @Override public boolean sendKeyEvent(KeyEvent event) {
                    int key = event.getKeyCode();
                    int action = clipboardAction(event);
                    if (action != 0) {
                        return event.getAction() != KeyEvent.ACTION_DOWN
                                || performContextMenuAction(action);
                    }
                    if (event.getAction() == KeyEvent.ACTION_MULTIPLE) {
                        String text = event.getCharacters();
                        if (text != null) return commitText(text, 1);
                    }
                    if (event.getAction() == KeyEvent.ACTION_DOWN) {
                        switch (key) {
                            case KeyEvent.KEYCODE_DEL: return deleteSurroundingText(1, 0);
                            case KeyEvent.KEYCODE_FORWARD_DEL: return deleteSurroundingText(0, 1);
                            case KeyEvent.KEYCODE_ENTER:
                                finishComposingText();
                                return edit(ENTER, null, 0, 0);
                        }
                        // Some keyboards send printable KeyEvents rather than commitText.
                        int codePoint = event.getUnicodeChar();
                        if (!event.isCtrlPressed() && !event.isMetaPressed()
                                && codePoint > 0 && Character.isValidCodePoint(codePoint)
                                && !Character.isISOControl(codePoint)) {
                            return commitText(new String(Character.toChars(codePoint)), 1);
                        }
                    }
                    return super.sendKeyEvent(event);
                }
            };
        }
    }

    @Override public void onGlobalLayout() {
        super.onGlobalLayout();
        View decor = getWindow().getDecorView();
        WindowInsets insets = decor.getRootWindowInsets();
        if (insets != null) updateSafeInsets(decor, insets);
    }

    // Android 7–10 lack typed WindowInsets queries, so use the legacy
    // system window accessors on those versions.
    @SuppressWarnings("deprecation")
    private void updateSafeInsets(View decor, WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= 30) {
            // The Back button and the keyboard's own close button hide the IME
            // without the app asking. egui still thinks the field has focus, so
            // the next tap would only reopen the stale editor.
            if (keyboard != null && keyboard.activation != 0) {
                // Insets may still report hidden after a show request is
                // accepted. Only a visible-to-hidden transition ends editing.
                boolean imeVisible = insets.isVisible(WindowInsets.Type.ime());
                if (keyboard.imeWasVisible && !imeVisible && !keyboard.showPending) {
                    imeHiddenBySystem();
                }
                keyboard.imeWasVisible = imeVisible;
            }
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

    // Canvas handles the system color fonts, including COLRv1 on Android 15+.
    // This method only draws into a private bitmap; it can run on the GL thread.
    public int[] rasterizeEmoji(String cluster, float size) {
        if (cluster.isEmpty() || cluster.length() > 64 || !(size > 0 && size <= 256)) return null;
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setTextSize(size);
        int pad = (int) Math.ceil(size / 4);
        int baseline = (int) Math.ceil(-paint.ascent()) + pad;
        int width = (int) Math.ceil(paint.measureText(cluster)) + pad * 2;
        int height = baseline + (int) Math.ceil(paint.descent()) + pad;
        if (width > 1024 || height > 512) return null;
        Bitmap bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        try {
            new Canvas(bitmap).drawText(cluster, pad, baseline, paint);
            int[] result = new int[3 + width * height];
            result[0] = width;
            result[1] = -pad;
            result[2] = -baseline;
            bitmap.getPixels(result, 3, width, 0, 0, width, height);
            return result;
        } finally {
            bitmap.recycle();
        }
    }

    public boolean copyShareText(String text) {
        // Write to the clipboard for this activity's display. Android can deny
        // reading the clipboard during a window-focus transition even though
        // it accepts writes. Don't gate a write or its feedback on a paste read.
        ClipboardManager clipboard = getSystemService(ClipboardManager.class);
        if (clipboard == null) return false;
        clipboard.setPrimaryClip(ClipData.newPlainText("EMWebShare", text));
        return true;
    }

    public String pasteShareText() {
        return primaryClipText(getSystemService(ClipboardManager.class));
    }

    private static String primaryClipText(ClipboardManager clipboard) {
        ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) return null;
        CharSequence text = clip.getItemAt(0).getText();
        return text == null ? null : text.toString();
    }

    public String deviceName() {
        return Build.MODEL != null && !Build.MODEL.isEmpty() ? Build.MODEL : "Android";
    }

    private static void addAddress(LinkedHashSet<String> addresses, InetAddress ip) {
        if (ip instanceof Inet4Address && !ip.isLoopbackAddress() && !ip.isAnyLocalAddress()) {
            addresses.add(ip.getHostAddress());
        }
    }

    // Use a snapshot of all networks: the default route can be cellular
    // or a VPN even when a Wi-Fi or Ethernet LAN is available for sharing.
    @SuppressWarnings("deprecation")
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

    // NativeActivity has no AndroidX, so the Activity Result callbacks are the
    // only way to receive a document picker result.
    @SuppressWarnings("deprecation")
    public void pickStorage() {
        runOnUiThread(() -> {
            try {
                if (Build.VERSION.SDK_INT >= 30 && !android.os.Environment.isExternalStorageManager()) {
                    Intent access = new Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                            Uri.parse("package:" + getPackageName()));
                    try { startActivityForResult(access, STORAGE_ACCESS); }
                    catch (android.content.ActivityNotFoundException unavailable) {
                        startActivityForResult(new Intent(android.provider.Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION), STORAGE_ACCESS);
                    }
                } else if (Build.VERSION.SDK_INT < 30
                        && checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)
                        != android.content.pm.PackageManager.PERMISSION_GRANTED) {
                    requestPermissions(new String[]{android.Manifest.permission.READ_EXTERNAL_STORAGE,
                            android.Manifest.permission.WRITE_EXTERNAL_STORAGE}, STORAGE_PERMISSION);
                } else openStorageTree();
            } catch (RuntimeException error) { storageFailed(error); }
        });
    }

    @SuppressWarnings("deprecation")
    private void openStorageTree() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION | Intent.FLAG_GRANT_PREFIX_URI_PERMISSION);
        startActivityForResult(intent, STORAGE_TREE);
    }

    private void storageFailed(Exception error) {
        reportNotice("Could not choose temporary storage: " + error.getMessage());
        storageResult("");
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] grants) {
        super.onRequestPermissionsResult(request, permissions, grants);
        if (request != STORAGE_PERMISSION) return;
        if (checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)
                != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            reportNotice("Storage permission was not granted");
            storageResult("");
            return;
        }
        try { openStorageTree(); } catch (RuntimeException error) { storageFailed(error); }
    }

    private java.io.File storagePath(Uri tree) throws IOException {
        if (!"com.android.externalstorage.documents".equals(tree.getAuthority())) {
            throw new IOException("Choose a local device or SD-card folder, not a cloud/provider folder");
        }
        String[] parts = DocumentsContract.getTreeDocumentId(tree).split(":", 2);
        java.io.File root = null;
        if ("primary".equalsIgnoreCase(parts[0])) {
            root = android.os.Environment.getExternalStorageDirectory();
        } else if (Build.VERSION.SDK_INT >= 30) {
            android.os.storage.StorageManager manager = getSystemService(android.os.storage.StorageManager.class);
            for (android.os.storage.StorageVolume volume : manager.getStorageVolumes()) {
                if (parts[0].equalsIgnoreCase(volume.getUuid())) root = volume.getDirectory();
            }
        } else {
            for (java.io.File directory : getExternalFilesDirs(null)) {
                if (directory == null) continue;
                java.io.File volume = directory;
                for (int i = 0; i < 4 && volume != null; i++) volume = volume.getParentFile();
                if (volume != null && parts[0].equalsIgnoreCase(volume.getName())) root = volume;
            }
        }
        if (root == null) throw new IOException("The selected storage volume is unavailable");
        root = root.getCanonicalFile();
        java.io.File folder = new java.io.File(root, parts.length == 2 ? parts[1] : "").getCanonicalFile();
        if (!folder.equals(root) && !folder.getPath().startsWith(root.getPath() + java.io.File.separator)) {
            throw new IOException("Invalid storage folder");
        }
        if (!folder.isDirectory()) throw new IOException("The selected folder is unavailable");
        return folder;
    }

    @SuppressWarnings("deprecation")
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

    @SuppressWarnings("deprecation")
    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == STORAGE_ACCESS) {
            if (Build.VERSION.SDK_INT >= 30 && android.os.Environment.isExternalStorageManager()) {
                try { openStorageTree(); } catch (RuntimeException error) { storageFailed(error); }
            } else {
                reportNotice("All files access was not granted; temporary storage was not changed");
                storageResult("");
            }
            return;
        }
        if (request == STORAGE_TREE) {
            if (result != RESULT_OK || data == null || data.getData() == null) { storageResult(""); return; }
            new Thread(() -> {
                try {
                    Uri tree = data.getData();
                    java.io.File folder = storagePath(tree);
                    int flags = data.getFlags() & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
                    getContentResolver().takePersistableUriPermission(tree, flags);
                    storageResult(folder.getPath());
                } catch (IOException | RuntimeException error) { storageFailed(error); }
            }, "storage-picker").start();
            return;
        }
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
