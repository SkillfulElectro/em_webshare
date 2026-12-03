package com.FC.EmWebShare;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.util.Log;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.Enumeration;
import java.util.List;
import java.util.Locale;

public class Utils {

    private static final String TAG = "EMWS-IP";

    /**
     * Finds the address other devices on the same network can reach this
     * phone at. In order of how trustworthy each answer is:
     *
     *  1. Every network Android knows about, looking ONLY at real Wi-Fi /
     *     Ethernet ones and skipping anything that is a VPN. Looking only
     *     at the "active" network (what an earlier version did) goes wrong
     *     two ways: with a VPN running, the active network IS the VPN and
     *     its tunnel address (10.x.x.x etc.) gets shown as if it were the
     *     LAN address; and on a Wi-Fi with no internet, Android keeps mobile
     *     data as the active network, so Wi-Fi was skipped entirely.
     *  2. A scan of the raw interfaces by name — this is what finds the
     *     hotspot (the phone HOSTING the Wi-Fi) or USB tethering, since
     *     neither shows up as a Network the phone is a client of.
     *  3. The legacy WifiInfo value, then 127.0.0.1.
     */
    public static String getLocalIpAddress(Context context) {
        String ip = fromLanNetworks(context);
        if (ip != null) { Log.i(TAG, "using network address " + ip); return ip; }

        ip = fromInterfaces(false);
        if (ip != null) { Log.i(TAG, "using interface address " + ip); return ip; }

        try {
            WifiManager wm = (WifiManager) context.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            WifiInfo wi = wm.getConnectionInfo();
            int raw = wi.getIpAddress();
            if (raw != 0) {
                ip = (raw & 0xFF) + "." + ((raw >> 8) & 0xFF) + "." + ((raw >> 16) & 0xFF) + "." + ((raw >> 24) & 0xFF);
                Log.i(TAG, "using legacy WifiInfo address " + ip);
                return ip;
            }
        } catch (Exception e) {}

        // Last resort, deliberately after everything better: any non-loopback
        // IPv4 at all, even a cellular one, rather than a useless 127.0.0.1.
        ip = fromInterfaces(true);
        if (ip != null) { Log.i(TAG, "using last-resort address " + ip); return ip; }
        return "127.0.0.1";
    }

    private static String fromLanNetworks(Context context) {
        try {
            ConnectivityManager cm = (ConnectivityManager) context.getSystemService(Context.CONNECTIVITY_SERVICE);
            if (cm == null) return null;
            Network[] nets = cm.getAllNetworks(); // deprecated in API 31 but still works, and is the only way to see non-default networks
            String wifi = null, ethernet = null;
            for (int i = 0; i < nets.length; i++) {
                NetworkCapabilities caps = cm.getNetworkCapabilities(nets[i]);
                if (caps == null) continue;
                // A VPN is never the LAN, even when it's riding on Wi-Fi.
                if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) continue;
                boolean isWifi = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI);
                boolean isEth  = caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET);
                if (!isWifi && !isEth) continue;
                LinkProperties lp = cm.getLinkProperties(nets[i]);
                if (lp == null) continue;
                List<LinkAddress> addrs = lp.getLinkAddresses();
                for (int j = 0; j < addrs.size(); j++) {
                    InetAddress a = addrs.get(j).getAddress();
                    if (a instanceof Inet4Address && !a.isLoopbackAddress() && !a.isLinkLocalAddress()) {
                        Log.i(TAG, "network " + lp.getInterfaceName() + " -> " + a.getHostAddress());
                        if (isWifi && wifi == null) wifi = a.getHostAddress();
                        else if (isEth && ethernet == null) ethernet = a.getHostAddress();
                        break;
                    }
                }
            }
            return wifi != null ? wifi : ethernet;
        } catch (Exception e) {
            Log.w(TAG, "network lookup failed: " + e);
            return null;
        }
    }

    /**
     * Picks by interface NAME first (that's what tells a real LAN from
     * cellular/VPN/virtual interfaces), then prefers private-range addresses.
     * With lastResort=false, interfaces that can't be a LAN are skipped
     * outright instead of merely scoring lower.
     */
    private static String fromInterfaces(boolean lastResort) {
        String best = null;
        int bestScore = -1;
        try {
            Enumeration<NetworkInterface> en = NetworkInterface.getNetworkInterfaces();
            while (en != null && en.hasMoreElements()) {
                NetworkInterface intf = en.nextElement();
                try {
                    if (!intf.isUp() || intf.isLoopback()) continue;
                } catch (Exception e) { continue; }

                String name = intf.getName() == null ? "" : intf.getName().toLowerCase(Locale.US);
                boolean notLan = name.startsWith("rmnet") || name.startsWith("ccmni")
                        || name.startsWith("pdp") || name.startsWith("ppp") || name.startsWith("tun")
                        || name.startsWith("tap") || name.startsWith("v4-") || name.startsWith("dummy")
                        || name.startsWith("clat") || name.startsWith("p2p") || name.startsWith("ip6")
                        || name.startsWith("sit") || name.startsWith("veth") || name.startsWith("docker")
                        || name.startsWith("wg") || name.startsWith("ipsec");
                if (notLan && !lastResort) continue;

                int tier;
                if (name.startsWith("wlan"))                                              tier = 5; // Wi-Fi client
                else if (name.startsWith("swlan") || name.startsWith("ap")
                         || name.startsWith("softap"))                                    tier = 4; // phone hosting a hotspot
                else if (name.startsWith("eth"))                                          tier = 3;
                else if (name.startsWith("rndis") || name.startsWith("usb")
                         || name.startsWith("bt-pan") || name.startsWith("bnep"))         tier = 2; // USB / Bluetooth tethering
                else                                                                      tier = 1;

                for (Enumeration<InetAddress> ea = intf.getInetAddresses(); ea.hasMoreElements(); ) {
                    InetAddress a = ea.nextElement();
                    if (!(a instanceof Inet4Address) || a.isLoopbackAddress() || a.isLinkLocalAddress()) continue;
                    int score = tier * 10 + (a.isSiteLocalAddress() ? 5 : 0);
                    Log.i(TAG, "interface " + name + " -> " + a.getHostAddress() + " score " + score);
                    if (score > bestScore) { bestScore = score; best = a.getHostAddress(); }
                }
            }
        } catch (Exception e) {}
        return best;
    }
}