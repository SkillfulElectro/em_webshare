package com.FC.EmWebShare;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;

public final class SharingService extends Service {
    private static final String CHANNEL = "lan_sessions";
    // Main-looper state shared with the activity; never retain the activity or an Intent.
    private static SharingService active;
    private static boolean starting, hosting;
    private static int peers;

    static void update(Context context, boolean host, int connections, boolean visible) {
        hosting = host;
        peers = connections;
        if (active != null) {
            if (hosting || peers > 0) active.promote();
            else active.finishSession();
        } else if (!starting && visible && (hosting || peers > 0)) {
            Intent service = new Intent(context, SharingService.class);
            if (Build.VERSION.SDK_INT >= 26) context.startForegroundService(service);
            else context.startService(service);
            starting = true;
        }
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        starting = false;
        active = this;
        // Even a failed connection can close before service startup. Promote first to
        // meet Android's deadline, then retire immediately if no session remains.
        promote();
        if (!hosting && peers == 0) finishSession();
        return START_NOT_STICKY;
    }

    private void finishSession() {
        active = null;
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override public void onDestroy() {
        if (active == this) active = null;
        super.onDestroy();
    }

    // The channel constructor needs Android 8 and the priority constructor is
    // the fallback below it, so one of the two is always deprecated.
    @SuppressWarnings("deprecation")
    private void promote() {
        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationManager manager = getSystemService(NotificationManager.class);
            manager.createNotificationChannel(new NotificationChannel(CHANNEL, "LAN sharing", NotificationManager.IMPORTANCE_LOW));
            builder = new Notification.Builder(this, CHANNEL);
        } else {
            builder = new Notification.Builder(this).setPriority(Notification.PRIORITY_LOW);
        }
        Intent open = new Intent(this, ShareActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        String detail = hosting ? "Hosting a LAN room" : "LAN connection active";
        if (peers > 0) detail = (hosting ? detail + " · " : "") + peers + (peers == 1 ? " peer session" : " peer sessions");
        Notification notification = builder.setSmallIcon(R.drawable.ic_share_status)
                .setContentTitle("EMWebShare").setContentText(detail)
                .setContentIntent(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .setOnlyAlertOnce(true).setOngoing(true).setShowWhen(false).build();
        if (Build.VERSION.SDK_INT >= 29) startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE);
        else startForeground(1, notification);
    }

    @Override public IBinder onBind(Intent intent) { return null; }
}
