package com.FC.EmWebShare;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.OpenableColumns;
import java.io.IOException;
import java.util.ArrayDeque;
import java.util.HashSet;

public final class ShareActivity extends NativeActivity {
    static { System.loadLibrary("emwebshare"); }
    private static native void documentResult(int descriptor, String name);
    private static native void documentsFinished();
    private static final int FILES = 41, FOLDER = 42, SAVE = 43;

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
