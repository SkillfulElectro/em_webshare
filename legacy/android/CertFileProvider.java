package com.FC.EmWebShare;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.res.AssetFileDescriptor;
import android.database.Cursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import java.io.File;
import java.io.FileNotFoundException;

/**
 * Serves exactly one file — the exported certificate — as a content:// URI
 * so it can be handed to another app's Intent (share sheet, or Android's
 * own certificate installer) without a raw file:// Uri, which modern
 * Android refuses to hand across apps (FileUriExposedException).
 *
 * This exists purely to avoid needing androidx.core.content.FileProvider,
 * which is part of AndroidX and therefore off-limits here — everything
 * below is plain android.content.ContentProvider, part of the base
 * platform SDK on every device.
 */
public class CertFileProvider extends ContentProvider {

    public static final String AUTHORITY = "com.FC.EmWebShare.certprovider";

    @Override
    public boolean onCreate() { return true; }

    /** The only file this provider will ever serve, regardless of the requested Uri path. */
    private File targetFile() {
        return new File(getContext().getFilesDir(), "EMWebShare.crt");
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        return ParcelFileDescriptor.open(targetFile(), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) { return "application/x-x509-ca-cert"; }

    // Only enough of Cursor's contract to satisfy apps that politely probe
    // for a display name / size before opening (some share-sheet targets
    // do this) — everything else about this provider is intentionally inert.
    @Override
    public Cursor query(Uri uri, String[] projection, String selection,
                         String[] selectionArgs, String sortOrder) {
        return null;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        throw new UnsupportedOperationException("read-only provider");
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException("read-only provider");
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException("read-only provider");
    }
}