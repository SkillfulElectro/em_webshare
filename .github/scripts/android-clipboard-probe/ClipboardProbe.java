package org.emwebshare.clipboardprobe;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.util.Log;
import java.util.regex.Pattern;

/** CI-only second app: Android grants clipboard reads when its window gains focus. */
public final class ClipboardProbe extends Activity {
    private boolean checked;

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused || checked) return;
        checked = true;
        ClipboardManager clipboard = getSystemService(ClipboardManager.class);
        ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        String expected = getIntent().getStringExtra("expected");
        CharSequence actual = clip == null || clip.getItemCount() == 0 ? null : clip.getItemAt(0).getText();
        boolean matches = expected != null && actual != null
                && (getIntent().getBooleanExtra("pattern", false)
                    ? Pattern.matches(expected, actual) : expected.contentEquals(actual));
        Log.i("EMWSClipboardSmoke", getIntent().getStringExtra("token") + ": " + matches);
        finish();
    }
}
