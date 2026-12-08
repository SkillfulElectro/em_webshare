package org.emwebshare.clipboardprobe;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.os.Bundle;
import android.util.Log;
import android.widget.EditText;
import java.util.regex.Pattern;

/** CI-only second app: paste through an ordinary Android text field. */
public final class ClipboardProbe extends Activity {
    private EditText field;
    private boolean checked;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        field = new EditText(this);
        field.setShowSoftInputOnFocus(false);
        setContentView(field);
        field.requestFocus();
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused || checked) return;
        checked = true;
        String expected = getIntent().getStringExtra("expected");
        String seed = getIntent().getStringExtra("seed");
        if (seed != null) {
            getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Smoke", seed));
            finish();
            return;
        }
        field.onTextContextMenuItem(android.R.id.pasteAsPlainText);
        CharSequence actual = field.getText();
        boolean matches = expected != null
                && (getIntent().getBooleanExtra("pattern", false)
                    ? Pattern.matches(expected, actual) : expected.contentEquals(actual));
        Log.i("EMWSClipboardSmoke", getIntent().getStringExtra("token") + ": " + matches);
        finish();
    }
}
