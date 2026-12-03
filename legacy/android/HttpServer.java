package com.FC.EmWebShare;

import android.content.res.AssetManager;
import java.io.*;
import java.net.*;
import java.nio.channels.*;
import java.text.SimpleDateFormat;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicBoolean;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

public class HttpServer implements Runnable {
    private static final int BUF = 1048576; // 1 MB I/O buffer throughout

    private final int port;
    private final File cacheDir;
    private final AssetManager assets;
    private volatile boolean running = true;
    private volatile int boundPort = -1;
    private ServerSocket serverSocket;
    private ServerSocketChannel serverChannel;
    private static final int SOCK_BUF = 2097152; // 2 MB OS socket buffer (plenty for LAN — bandwidth-delay product at LAN latencies is far smaller than this even at Gigabit speeds)
    private final ExecutorService pool = Executors.newFixedThreadPool(48);

    // Lets an in-progress incoming upload be cancelled — from the app UI via
    // cancelUpload() (direct call, HttpServer runs in the same process), or
    // from the uploading browser itself simply aborting its own request.
    private final ConcurrentHashMap<String, AtomicBoolean> uploadCancelFlags = new ConcurrentHashMap<>();

    /** Cancels an in-progress incoming upload by filename, if one is running. */
    public void cancelUpload(String filename) {
        AtomicBoolean flag = uploadCancelFlags.get(filename);
        if (flag != null) flag.set(true);
    }
    private boolean passwordRequired = false;

    // Brute-force throttle: an IP that just sent a WRONG password has to wait
    // this long before another attempt from it is even checked. Only counts
    // failures — a correct password is never throttled, since a single page
    // load already fires off several authenticated requests near-
    // simultaneously (file list, chat history, the SSE connection) and
    // throttling those would break normal use, not just brute-forcing.
    // Unbounded map is fine here: a LAN has at most a handful of real
    // devices, nothing like the address-churn a public-internet service
    // would need to guard against.
    private static final long PASSWORD_RETRY_INTERVAL_MS = 3000;
    private final ConcurrentHashMap<String, Long> lastFailedPasswordAttempt = new ConcurrentHashMap<>();
    private String password = "";

    // Lets the app scope expensive things (WakeLock, high-perf WiFi lock)
    // to only the moments actual file bytes are moving, instead of the
    // entire time the server happens to be running. Idle time (server on,
    // nobody transferring) is the overwhelming majority of a typical
    // session, so this is where most of the battery saving comes from.
    public interface TransferListener {
        void onTransferStart();
        void onTransferEnd();
    }
    private volatile TransferListener transferListener;
    public void setTransferListener(TransferListener l) { this.transferListener = l; }

    // When set (before prepareAndBind() is called), the server listens over
    // TLS instead of plain HTTP. Built by SelfSignedCert on a background
    // thread and handed in from the app before starting the server.
    private SSLContext sslContext;
    public void setSslContext(SSLContext ctx) { this.sslContext = ctx; }

    // Whether HTTPS is the ACTIVE serving mode right now. sslContext being
    // set no longer implies this on its own: a cert is now kept ready even
    // while HTTPS is toggled off, purely so a stray https:// link can still
    // complete its handshake and get redirected back to http:// — TLS has
    // no lighter-weight way to say "wrong protocol" before finishing the
    // handshake, so completing it is unavoidable either way.
    private volatile boolean httpsPrimary;
    public void setHttpsPrimary(boolean primary) { this.httpsPrimary = primary; }
    public boolean isHttps() { return httpsPrimary; }

    // Raw PEM bytes of the current root CA certificate (public part only),
    // served at /cert.crt so it can be downloaded and installed as trusted
    // elsewhere. PEM (base64 text) rather than raw DER binary, since DER
    // under a .crt extension has been reported to trip up Android's
    // "Install a certificate" screen on some versions even when the
    // certificate itself is otherwise correct. Available in both HTTP and
    // HTTPS mode — fetching it over plain HTTP before ever turning HTTPS on
    // avoids the chicken-and-egg problem of needing to click through a TLS
    // warning just to grab the file that would prevent that warning.
    private volatile byte[] certPem;
    public void setCertPem(byte[] pem) { this.certPem = pem; }

    // When HTTPS is on, the same port also has to accept legacy plain-HTTP
    // requests (an old http:// bookmark/link) and bounce them to https://
    // on that SAME port — see the TLS sniffing in RequestHandler.run().
    // HTTP and HTTPS can't share a port at the protocol level (the very
    // first bytes are either a TLS handshake or plain HTTP text, something
    // has to look at them to tell which), but a single listener CAN peek
    // that first byte itself and route accordingly, which is what avoids
    // needing a second port entirely.

    final File chatFile;
    final Object chatLock = new Object();

    // ---- Uploads still in progress ----
    // While a file is being uploaded (from the site) or copied in (from the
    // app's picker), its bytes sit in "<name>.emws_tmp" and only get renamed
    // to <name> at the very end. This registry is what lets the file list
    // show such a file as "uploading" and lets a download follow the file
    // as it grows, instead of the file simply not existing for anyone until
    // the whole transfer is done.
    public static final class UploadState {
        // 0 = still going, 1 = finished fine, 2 = cancelled/failed
        volatile int state = 0;
    }
    private final ConcurrentHashMap<String, UploadState> inProgress = new ConcurrentHashMap<>();

    /** Call when an upload to <finalName> begins writing its .emws_tmp file. */
    public void markUploadStarted(String finalName) {
        inProgress.put(finalName, new UploadState());
        // Lets every open site tab refresh its list and show the new entry.
        SSEManager.getInstance().broadcast("file_added", "{}");
    }

    /** Call once the upload is over. success=true only AFTER the tmp file has been renamed to its final name. */
    public void markUploadFinished(String finalName, boolean success) {
        UploadState s = inProgress.remove(finalName);
        if (s != null) s.state = success ? 1 : 2;
    }

    /** True only if f sits directly inside the share folder (guards against names like "../something"). */
    private boolean isDirectChildOfCacheDir(File f) {
        try {
            File parent = f.getCanonicalFile().getParentFile();
            return parent != null && parent.equals(cacheDir.getCanonicalFile());
        } catch (IOException e) { return false; }
    }

    // ---- Chat: shared between the HTTP handlers above and MainActivity's
    // direct in-process calls (see MainActivity — talking to this server
    // over 127.0.0.1 for something that's actually the same running
    // process was pure unnecessary TCP/TLS overhead for zero benefit) ----

    /** Writes a chat message to the log and broadcasts it. Returns false if there was nothing to send. */
    public boolean postChatMessage(String username, String message) {
        if (message == null) return false;
        message = message.replace("\r\n", "\n").replace("\r", "\n");
        if (message.trim().isEmpty()) return false;
        if (username == null) username = "";
        username = username.trim();
        if (username.length() > 50) username = username.substring(0, 50);

        String time = new SimpleDateFormat("HH:mm", Locale.US).format(new java.util.Date());
        final String msgJson = "{\"username\":\"" + escapeJson(username) +
                         "\",\"message\":\"" + escapeJson(message) +
                         "\",\"time\":\""    + time + "\"}";

        synchronized (chatLock) {
            try {
                Writer w = new OutputStreamWriter(new FileOutputStream(chatFile, true), "UTF-8");
                BufferedWriter bw = new BufferedWriter(w);
                bw.write(msgJson); bw.newLine(); bw.close();
            } catch (IOException ignored) {}
        }
        SSEManager.getInstance().broadcast("chat_message", msgJson);

        // Housekeeping only — reads the whole file to check its length, so
        // it must never sit in front of the broadcast above (that was
        // adding real latency to every single message send).
        new Thread(new Runnable() { public void run() {
            synchronized (chatLock) { trimChatFile(); }
        }}).start();
        return true;
    }

    /** Same {"messages":[...],"total":N} shape the /api/chat/history endpoint returns, for direct in-process use too. */
    public String getChatHistoryJson(int offset) {
        List<String> lines = new ArrayList<>();
        synchronized (chatLock) {
            if (chatFile.exists()) {
                try {
                    BufferedReader br = new BufferedReader(
                            new InputStreamReader(new FileInputStream(chatFile), "UTF-8"));
                    String line;
                    while ((line = br.readLine()) != null)
                        if (!line.isEmpty()) lines.add(line);
                    br.close();
                } catch (IOException ignored) {}
            }
        }
        int total = lines.size();
        int start = Math.max(Math.max(0, total - 500), Math.min(offset, total));

        StringBuilder json = new StringBuilder("{\"messages\":[");
        for (int i = start; i < total; i++) {
            if (i > start) json.append(",");
            json.append(lines.get(i));
        }
        json.append("],\"total\":").append(total).append("}");
        return json.toString();
    }

    private void trimChatFile() {
        if (!chatFile.exists()) return;
        List<String> lines = new ArrayList<>();
        try {
            BufferedReader br = new BufferedReader(
                    new InputStreamReader(new FileInputStream(chatFile), "UTF-8"));
            String l;
            while ((l = br.readLine()) != null) if (!l.isEmpty()) lines.add(l);
            br.close();
        } catch (IOException e) { return; }
        if (lines.size() <= 600) return;
        List<String> trimmed = lines.subList(lines.size() - 500, lines.size());
        try {
            Writer w = new OutputStreamWriter(new FileOutputStream(chatFile, false), "UTF-8");
            BufferedWriter bw = new BufferedWriter(w);
            for (String l : trimmed) { bw.write(l); bw.newLine(); }
            bw.close();
        } catch (IOException ignored) {}
    }

    private static String extractJsonStr(String json, String key) {
        if (json == null) return "";
        String search = "\"" + key + "\":\"";
        int start = json.indexOf(search); if (start < 0) return "";
        start += search.length();
        StringBuilder sb = new StringBuilder(); int i = start;
        while (i < json.length()) {
            char c = json.charAt(i);
            if (c == '\\' && i + 1 < json.length()) {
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
            if (c == '"') break;
            sb.append(c); i++;
        }
        return sb.toString();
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

    public HttpServer(int port, File cacheDir, AssetManager assets) {
        this.port     = port;
        this.cacheDir = cacheDir;
        this.assets   = assets;
        this.chatFile = new File(cacheDir.getParentFile(), "ChatMsgs.txt");
        cacheDir.mkdirs();
    }

    public int getBoundPort() { return boundPort; }

    /**
     * Binds the listening socket, trying each port in turn (in case the
     * preferred one is already in use). Call this synchronously BEFORE
     * starting the thread so the caller knows which port actually got used.
     * A candidate of 0 means "let the OS pick any free port" — a guaranteed-
     * to-succeed last resort.
     */
    public int prepareAndBind(int... candidatePorts) throws IOException {
        IOException lastError = null;
        for (int p : candidatePorts) {
            try {
                // Always a single, plain, channel-backed listener — regardless
                // of whether HTTPS is on. Binding via a ServerSocketChannel
                // keeps accepted sockets channel-backed (socket.getChannel()
                // != null), which lets serveFileStream() use
                // FileChannel.transferTo() straight into the SocketChannel —
                // zero-copy sendfile, no buffer copies — for plain HTTP (and
                // for the sniffing peek itself, on every connection). When a
                // connection turns out to actually be TLS, RequestHandler.run()
                // wraps that same socket into a real SSLSocket per-connection;
                // see isTls there for why the zero-copy path correctly stops
                // applying once that happens.
                serverChannel = ServerSocketChannel.open();
                serverSocket  = serverChannel.socket();
                serverSocket.setReuseAddress(true);
                serverSocket.setSoTimeout(1000);
                serverSocket.bind(new InetSocketAddress(p));
                boundPort = serverSocket.getLocalPort();
                return boundPort;
            } catch (IOException e) {
                lastError = e;
                try { if (serverSocket != null) serverSocket.close(); } catch (IOException ignored) {}
                try { if (serverChannel != null) serverChannel.close(); } catch (IOException ignored) {}
                serverSocket = null; serverChannel = null;
            }
        }
        throw lastError != null ? lastError : new IOException("No candidate ports supplied");
    }

    /** Reads one line the same way readLine() elsewhere does, but as a static helper usable before a connection's protocol (plain/TLS) is known. */
    private static String readLineFrom(InputStream in) throws IOException {
        ByteArrayOutputStream bos = new ByteArrayOutputStream(256);
        int prev = -1, b;
        while ((b = in.read()) != -1) {
            if (b == '\n') {
                byte[] d = bos.toByteArray();
                return new String(d, 0, (prev == '\r') ? d.length - 1 : d.length, "UTF-8");
            }
            bos.write(b); prev = b;
        }
        return new String(bos.toByteArray(), "UTF-8");
    }

    public void setPassword(String pass, boolean required) {
        this.password = pass; this.passwordRequired = required;
    }

    public void stop() {
        running = false;
        // Order matters: stop broadcasting and close every WS client's socket
        // BEFORE force-interrupting connection threads. Interrupting a thread
        // blocked on a channel-backed socket's I/O (our plain-HTTP path binds
        // via ServerSocketChannel for zero-copy downloads) can leave that
        // channel in a broken state; if the broadcast sender thread is still
        // trying to write to it at that exact moment, that's the crash.
        SSEManager.getInstance().shutdown();
        try { if (serverSocket != null) serverSocket.close(); } catch (Exception e) {}
        try { if (serverChannel != null) serverChannel.close(); } catch (Exception e) {}
        pool.shutdownNow();
        synchronized (chatLock) { if (chatFile.exists()) chatFile.delete(); }
        File[] tmp = cacheDir.listFiles();
        if (tmp != null) for (File f : tmp)
            if (f.getName().endsWith(".emws_tmp")) f.delete();
    }

    @Override
    public void run() {
        try {
            if (serverSocket == null) prepareAndBind(port);
            while (running) {
                try {
                    Socket client = serverSocket.accept();
                    // ── Socket tuning for maximum throughput ──
                    client.setTcpNoDelay(true);               // no Nagle delay
                    client.setKeepAlive(true);                 // OS-level backstop for detecting dead peers
                    client.setSendBufferSize(SOCK_BUF);        // 2 MB OS send buf
                    client.setReceiveBufferSize(SOCK_BUF);     // 2 MB OS recv buf
                    client.setSoTimeout(120000);
                    pool.execute(new RequestHandler(client));
                } catch (SocketTimeoutException ignored) {
                } catch (IOException e) { if (running) e.printStackTrace(); }
            }
        } catch (IOException e) { if (running) e.printStackTrace(); }
        finally { stop(); }
    }

    /**
     * Thin wrapper around an already-accepted, already-connected Socket,
     * whose only real job is making getInputStream() return a stream that
     * still has one already-peeked byte in it.
     *
     * Why this exists: Android's SSLSocketFactory only has
     * createSocket(Socket, String, int, boolean) — confirmed by an actual
     * build failure, not just docs — which reads handshake bytes via
     * socket.getInputStream() itself, with no parameter for "here's a byte
     * I already read." (A newer (Socket, InputStream, boolean) overload
     * exists on some non-Android JDKs for exactly this use case, but
     * Android's implementation doesn't have it.) Since Socket.close() on an
     * already-closed socket is a documented no-op, RequestHandler's own
     * finally-block close() staying in place alongside this wrapper's
     * delegated close() is safe either way.
     */
    private static final class PeekedSocket extends Socket {
        private final Socket real;
        private final InputStream peekedIn;
        PeekedSocket(Socket real, InputStream peekedIn) { this.real = real; this.peekedIn = peekedIn; }

        @Override public InputStream getInputStream() { return peekedIn; }
        @Override public OutputStream getOutputStream() throws IOException { return real.getOutputStream(); }
        @Override public InetAddress getInetAddress() { return real.getInetAddress(); }
        @Override public InetAddress getLocalAddress() { return real.getLocalAddress(); }
        @Override public int getPort() { return real.getPort(); }
        @Override public int getLocalPort() { return real.getLocalPort(); }
        @Override public SocketAddress getRemoteSocketAddress() { return real.getRemoteSocketAddress(); }
        @Override public SocketAddress getLocalSocketAddress() { return real.getLocalSocketAddress(); }
        @Override public boolean isConnected() { return real.isConnected(); }
        @Override public boolean isBound() { return real.isBound(); }
        @Override public boolean isClosed() { return real.isClosed(); }
        @Override public boolean isInputShutdown() { return real.isInputShutdown(); }
        @Override public boolean isOutputShutdown() { return real.isOutputShutdown(); }
        @Override public void close() throws IOException { real.close(); }
        @Override public void setSoTimeout(int t) throws SocketException { real.setSoTimeout(t); }
        @Override public int getSoTimeout() throws SocketException { return real.getSoTimeout(); }
        @Override public void setTcpNoDelay(boolean on) throws SocketException { real.setTcpNoDelay(on); }
        @Override public boolean getTcpNoDelay() throws SocketException { return real.getTcpNoDelay(); }
        @Override public void setKeepAlive(boolean on) throws SocketException { real.setKeepAlive(on); }
        @Override public boolean getKeepAlive() throws SocketException { return real.getKeepAlive(); }
        @Override public void shutdownInput() throws IOException { real.shutdownInput(); }
        @Override public void shutdownOutput() throws IOException { real.shutdownOutput(); }
    }

    // =====================================================================
    private class RequestHandler implements Runnable {
        private final Socket socket;
        // True only if THIS connection got sniffed as a real TLS handshake
        // and wrapped accordingly — see run() below. serveFileStream()'s
        // zero-copy check depends on this, not just socket.getChannel(),
        // because the underlying raw socket stays channel-backed either
        // way; only isTls says whether we're actually now talking through
        // an SSLSocket layered on top of it.
        private boolean isTls = false;
        RequestHandler(Socket s) { this.socket = s; }

        @Override
        public void run() {
            try {
                InputStream  rawIn  = socket.getInputStream();
                OutputStream rawOut = socket.getOutputStream();
                InputStream  in;
                OutputStream out;

                if (sslContext != null) {
                    // Peek the very first byte without consuming it — a TLS
                    // handshake's first record always starts with content
                    // type 0x16 (handshake), so anything else must be a
                    // plain-HTTP request. This is what lets ONE port serve
                    // both directions, instead of needing a separate port.
                    PushbackInputStream peek = new PushbackInputStream(rawIn, 1);
                    int first = peek.read();
                    if (first == -1) return; // connected, sent nothing, gave up — nothing to do
                    peek.unread(first);

                    if (first == 0x16) {
                        // A real TLS handshake attempt — this gets completed
                        // regardless of whether HTTPS is the active mode right
                        // now, because TLS has no lighter-weight way to say
                        // "wrong protocol, go elsewhere" before the handshake
                        // finishes. If HTTPS isn't active, this is just a
                        // stale https:// bookmark/link, and completing the
                        // handshake is the only way to then redirect it back
                        // to http:// — there's no way to bounce it before that.
                        //
                        // Wrapping in PeekedSocket is what lets the peeked byte
                        // survive into the handshake — see its class doc for why
                        // that's needed instead of a more direct approach.
                        PeekedSocket peeked = new PeekedSocket(socket, peek);
                        SSLSocketFactory ssf = sslContext.getSocketFactory();
                        SSLSocket sslSocket = (SSLSocket) ssf.createSocket(peeked, null, boundPort, true);
                        sslSocket.setUseClientMode(false); // we're the server side of this handshake
                        try {
                            sslSocket.setEnabledProtocols(new String[]{"TLSv1.3", "TLSv1.2"});
                        } catch (IllegalArgumentException e) {
                            try { sslSocket.setEnabledProtocols(new String[]{"TLSv1.2"}); }
                            catch (IllegalArgumentException ignored) {}
                        }
                        sslSocket.startHandshake();
                        in  = sslSocket.getInputStream();
                        out = sslSocket.getOutputStream();

                        if (httpsPrimary) {
                            isTls = true;
                        } else {
                            handleSchemeRedirect(in, out, "http");
                            return;
                        }
                    } else if (httpsPrimary) {
                        // Doesn't look like TLS, and HTTPS IS the active mode
                        // — a legacy plain-HTTP request (an old bookmark/link
                        // from before HTTPS was turned on). Bounce it to
                        // https:// on this same port.
                        handleSchemeRedirect(peek, rawOut, "https");
                        return;
                    } else {
                        // Doesn't look like TLS, and HTTPS is OFF — this is
                        // just an ordinary plain request, serve it normally.
                        in = peek; out = rawOut;
                    }
                } else {
                    in = rawIn; out = rawOut;
                }

                // HTTP/1.1 keep-alive: handle requests on this connection in a
                // loop instead of one-request-then-close. Each iteration reads
                // one full request and decides whether to read another. This
                // avoids paying for a brand new TCP+TLS handshake (a real,
                // measurable cost, especially over TLS) for every single chat
                // poll, file-list refresh, and download — exactly like every
                // real HTTPS site already does by default.
                while (handleRequest(in, out)) { /* loop */ }
            }
            catch (Exception e) {
                // Swallowing this used to make TLS handshake failures (e.g. a
                // key that can't sign for the negotiated algorithm) look like
                // an unexplained ERR_CONNECTION_CLOSED with zero diagnostics.
                // Also covers the ordinary case of the keep-alive idle timeout
                // firing while waiting for a next request that never comes —
                // not an actual error, just this connection's natural end.
                android.util.Log.w("HttpServer", "Connection handling failed: " + e, e);
            }
            finally { try { socket.close(); } catch (IOException ignored) {} }
        }

        /** Reads just enough of a request to bounce it to targetScheme on this same port, then closes. */
        private void handleSchemeRedirect(InputStream in, OutputStream out, String targetScheme) {
            try {
                String reqLine = readLineFrom(in);
                if (reqLine == null || reqLine.isEmpty()) return;
                String[] rp = reqLine.split(" ");
                String path = rp.length >= 2 ? rp[1] : "/";

                String host = null, h;
                while (!(h = readLineFrom(in)).isEmpty()) {
                    int c = h.indexOf(':');
                    if (c > 0 && h.substring(0, c).trim().equalsIgnoreCase("host")) {
                        host = h.substring(c + 1).trim();
                    }
                }
                if (host != null) {
                    int colon = host.indexOf(':'); // strip whatever port the client sent — same port either way, only the scheme changes
                    if (colon >= 0) host = host.substring(0, colon);
                } else {
                    host = socket.getLocalAddress().getHostAddress();
                }

                String location = targetScheme + "://" + host + ":" + boundPort + path; // SAME port — no second listener needed
                byte[] resp = ("HTTP/1.1 301 Moved Permanently\r\n" +
                        "Location: " + location + "\r\n" +
                        "Content-Length: 0\r\n" +
                        "Connection: close\r\n\r\n").getBytes("UTF-8");
                out.write(resp);
                out.flush();
            } catch (IOException ignored) {
            }
        }

        /** Handles exactly one request on this connection. Returns true if the connection should stay open for another. */
        private boolean handleRequest(InputStream in, OutputStream out) throws IOException {
            String req = readLine(in);
            if (req == null || req.isEmpty()) return false; // client closed the connection — nothing more to read
            String[] parts = req.split(" ");
            if (parts.length < 2) return false;
            String method = parts[0], path = parts[1];

            Map<String, String> hdrs = new LinkedHashMap<>();
            String h;
            while (!(h = readLine(in)).isEmpty()) {
                int c = h.indexOf(':');
                if (c > 0) hdrs.put(h.substring(0, c).trim().toLowerCase(),
                                    h.substring(c + 1).trim());
            }

            // HTTP/1.1 defaults to persistent connections; only close if the
            // client explicitly asks to, same as any real HTTP/1.1 server.
            String connHdr = hdrs.get("connection");
            boolean keepAlive = connHdr == null || !connHdr.trim().equalsIgnoreCase("close");

            // Password guard
            if (passwordRequired) {
                boolean pub = path.equals("/") || path.startsWith("/?")
                        || path.startsWith("/styles.css")
                        || path.startsWith("/scripts.js")
                        || path.startsWith("/favicon.svg");
                if (!pub) {
                    // The app itself no longer makes any loopback calls at
                    // all (see SSEManager.Listener / HttpServer.postChatMessage
                    // / getChatHistoryJson — MainActivity talks to those
                    // directly in-process now, not over 127.0.0.1). This
                    // exemption is purely defensive at this point: no
                    // external attacker can spoof a connection FROM
                    // 127.0.0.1 without already having code running on the
                    // phone itself, at which point this check isn't
                    // providing real protection anyway — so a genuine
                    // loopback connection (e.g. someone debugging via curl
                    // from an adb shell on the device) still isn't throttled.
                    boolean isLoopback = socket.getInetAddress() != null
                            && socket.getInetAddress().isLoopbackAddress();

                    if (!isLoopback) {
                        String remoteIp = socket.getInetAddress() != null
                                ? socket.getInetAddress().getHostAddress() : "";
                        Long lastFail = lastFailedPasswordAttempt.get(remoteIp);
                        if (lastFail != null && System.currentTimeMillis() - lastFail < PASSWORD_RETRY_INTERVAL_MS) {
                            // Still in the cooldown from a PRIOR wrong guess
                            // from this IP — reject immediately without even
                            // checking this one. Response is identical to an
                            // ordinary wrong-password 401, so it can't be
                            // used to distinguish "wrong" from "too fast."
                            send401(out, keepAlive); return keepAlive;
                        }
                    }

                    String qp = getQueryParam(path, "password");
                    if (qp == null || !qp.equals(password)) {
                        // Only an actually-provided, actually-wrong password
                        // counts as a "guess" for throttling purposes. A
                        // request with NO password at all — which is exactly
                        // what background polling (chat, file list, SSE)
                        // keeps sending before the user has entered anything
                        // yet — isn't someone guessing, it's just an
                        // unauthenticated request; treating it as a guess
                        // meant the throttle window kept getting renewed by
                        // those pollers indefinitely, so even a correct
                        // password typed in right after could still land
                        // inside a cooldown that never actually expired.
                        if (!isLoopback && qp != null && !qp.isEmpty()) {
                            String remoteIp = socket.getInetAddress() != null
                                    ? socket.getInetAddress().getHostAddress() : "";
                            lastFailedPasswordAttempt.put(remoteIp, System.currentTimeMillis());
                        }
                        send401(out, keepAlive); return keepAlive;
                    }
                }
            }

            if ("GET".equals(method)) {
                if (path.equals("/") || path.startsWith("/?"))
                    serveAsset(out, "web/index.html", "text/html", keepAlive);
                else if (path.startsWith("/styles.css"))
                    serveAsset(out, "web/styles.css", "text/css", keepAlive);
                else if (path.startsWith("/scripts.js"))
                    serveAsset(out, "web/scripts.js", "application/javascript", keepAlive);
                else if (path.startsWith("/favicon.svg"))
                    serveAsset(out, "web/favicon.svg", "image/svg+xml", keepAlive);
                else if (path.startsWith("/api/files"))
                    sendJsonFileList(out, keepAlive);
                else if (path.startsWith("/cert.crt"))
                    serveCert(out, keepAlive);
                else if (path.startsWith("/api/download")) {
                    // getQueryParam() already URL-decodes. Decoding AGAIN here
                    // used to turn a "+" in a real filename into a space (and
                    // choke on a "%"), so the lookup failed and the site said
                    // the file wasn't available — only for names with those
                    // characters, which is why it looked random.
                    String f = getQueryParam(path, "file");
                    File target = null;
                    if (f != null) {
                        File cand = new File(cacheDir, f);
                        // Must be a direct child of the share folder — a name
                        // like "../ChatMsgs.txt" must not reach outside it.
                        if (isDirectChildOfCacheDir(cand)) target = cand;
                    }
                    if (transferListener != null) transferListener.onTransferStart();
                    try {
                        serveFileStream(out, target, keepAlive, hdrs.get("range"));
                    } finally {
                        if (transferListener != null) transferListener.onTransferEnd();
                    }
                }
                else if (path.startsWith("/api/events")) {
                    handleSSE(out);
                    return false; // SSE is one dedicated long-lived connection — never reused afterward
                }
                else if (path.startsWith("/api/delete")) {
                    String f = getQueryParam(path, "file");
                    if (f != null) {
                        File d = new File(cacheDir, f);
                        if (d.exists() && isDirectChildOfCacheDir(d)) d.delete();
                        SSEManager.getInstance().broadcast("file_deleted", "{}");
                    }
                    send200(out, keepAlive);
                }
                else if (path.startsWith("/api/notify")) {
                    if ("add".equals(getQueryParam(path, "action")))
                        SSEManager.getInstance().broadcast("file_added", "{}");
                    send200(out, keepAlive);
                }
                else if (path.startsWith("/api/upload/cancel")) {
                    String f = getQueryParam(path, "file");
                    if (f != null) cancelUpload(f);
                    send200(out, keepAlive);
                }
                else if (path.startsWith("/api/chat/history"))
                    sendChatHistory(out, path, keepAlive);
                else
                    send404(out, keepAlive);

            } else if ("POST".equals(method)) {
                long contentLength = 0;
                try { contentLength = Long.parseLong(hdrs.get("content-length")); }
                catch (Exception ignored) {}

                // Wrapping the request body in a counting stream lets us verify
                // — regardless of exactly how the handler below consumed it —
                // that the full declared Content-Length was read off the
                // socket before moving on. Without this, any handler that
                // left even a few stray bytes unconsumed would desync the
                // next request read right off the wire, silently corrupting
                // it. This is what makes keep-alive safe to turn on here.
                CountingInputStream cin = new CountingInputStream(in);
                try {
                    if (path.startsWith("/api/upload")) {
                        String ct = hdrs.get("content-type");
                        if (ct != null && ct.contains("multipart/form-data")) {
                            String boundary = ct.substring(ct.indexOf("boundary=") + 9).trim();
                            // Some browsers/proxies quote the boundary value
                            // (boundary="----abc123" instead of boundary=----abc123).
                            // If left in, the delimiter we search for would include
                            // the quote characters and never match anything actually
                            // in the body — the read loop would then wait forever
                            // for a boundary that doesn't exist, and the client
                            // would see the request just hang with no response.
                            if (boundary.length() >= 2 && boundary.startsWith("\"") && boundary.endsWith("\"")) {
                                boundary = boundary.substring(1, boundary.length() - 1);
                            }
                            if (transferListener != null) transferListener.onTransferStart();
                            try {
                                parseMultipart(cin, boundary, cacheDir, contentLength);
                            } finally {
                                if (transferListener != null) transferListener.onTransferEnd();
                            }
                            SSEManager.getInstance().broadcast("file_added", "{}");
                            send200(out, keepAlive);
                        } else send400(out, keepAlive);

                    } else if (path.startsWith("/api/chat")) {
                        if (contentLength > 0) {
                            ByteArrayOutputStream bodyBuf = new ByteArrayOutputStream(
                                    (int) Math.min(contentLength, 65536L));
                            byte[] chunk = new byte[65536];
                            long remaining = contentLength;
                            while (remaining > 0) {
                                int r = cin.read(chunk, 0, (int) Math.min(chunk.length, remaining));
                                if (r == -1) break;
                                bodyBuf.write(chunk, 0, r);
                                remaining -= r;
                            }
                            handleChatPost(out, bodyBuf.toString("UTF-8"), keepAlive);
                        } else send400(out, keepAlive);
                    } else send404(out, keepAlive);
                } finally {
                    long remaining = contentLength - cin.count;
                    if (remaining > 0) {
                        byte[] drainBuf = new byte[8192];
                        while (remaining > 0) {
                            int r = in.read(drainBuf, 0, (int) Math.min(drainBuf.length, remaining));
                            if (r == -1) break;
                            remaining -= r;
                        }
                    }
                }
            } else { send404(out, keepAlive); return keepAlive; }

            return keepAlive;
        }

        /** Tracks exactly how many raw bytes were pulled off the socket for the current request body — see the drain step above. */
        private final class CountingInputStream extends FilterInputStream {
            long count = 0;
            CountingInputStream(InputStream in) { super(in); }
            @Override public int read() throws IOException {
                int b = super.read();
                if (b != -1) count++;
                return b;
            }
            @Override public int read(byte[] b, int off, int len) throws IOException {
                int n = super.read(b, off, len);
                if (n > 0) count += n;
                return n;
            }
        }

        // =================================================================
        //  MULTIPART UPLOAD — fixed pending-bytes buffer, 512 KB chunks
        // =================================================================
        private void parseMultipart(InputStream in, String boundary,
                                    File saveDir, long totalSize) throws IOException {
            byte[] delim = ("--" + boundary).getBytes("UTF-8");
            // 1 MB read buffer — reduces syscall overhead on fast networks.
            // Wrapped in a PushbackInputStream: once the closing boundary is
            // located inside a read buffer, anything read past it (the
            // trailing "--" end marker, or the next part's headers) gets
            // pushed back instead of thrown away. Previously those bytes
            // were discarded and then re-read directly from the socket,
            // which blocked for the full socket timeout whenever the
            // browser had already sent everything — that's what made web
            // uploads appear to hang at 99% until the timeout finally
            // kicked in. Buffer sized to the same worst case as `buf`
            // below (BUF + delim.length) since leftover bytes can never
            // exceed that.
            PushbackInputStream bis = new PushbackInputStream(
                    new BufferedInputStream(in, 1048576), BUF + delim.length);
            readLine(bis);

            final long INTERVAL = 1048576L; // broadcast every 1 MB (reduces lock contention)

            while (true) {
                // Read part headers
                ByteArrayOutputStream hBuf = new ByteArrayOutputStream(512);
                int nls = 0, b;
                while ((b = bis.read()) != -1) {
                    hBuf.write(b);
                    if (b == '\n') nls++;
                    else if (b != '\r') nls = 0;
                    if (nls == 2) break;
                }
                String filename = extractFilename(hBuf.toString("UTF-8"));
                if (filename == null) {
                    skipToBoundary(bis, delim);
                    if (readLine(bis).contains("--")) return;
                    continue;
                }

                filename = new File(filename).getName();
                final String fname = filename;
                File tmpFile = new File(saveDir, filename + ".emws_tmp");
                File outFile = new File(saveDir, filename);

                AtomicBoolean cancelFlag = new AtomicBoolean(false);
                uploadCancelFlags.put(fname, cancelFlag);

                // Only broadcast start for large-enough files (>512 KB)
                // — tiny files finish before the app can render a progress view
                if (totalSize > 524288) {
                    SSEManager.getInstance().broadcast("upload_progress",
                            progressJson(fname, 0, totalSize, false));
                    // Same threshold on purpose: a tiny file finishes before
                    // anyone could click download on it, and registering every
                    // one would just make every open tab re-fetch its list twice.
                    markUploadStarted(fname);
                }

                // pending = bytes at buf[0..pending-1] saved from previous chunk
                // that might be the start of a boundary — must NOT be written yet.
                // Reading into buf[pending..] preserves them across iterations.
                byte[] buf  = new byte[BUF + delim.length];
                int pending  = 0;
                boolean ended = false, isLast = false;
                long written = 0, lastBC = 0;

                FileOutputStream fos = new FileOutputStream(tmpFile);
                try {
                    int len;
                    while (!ended && (len = bis.read(buf, pending, BUF)) > 0) {
                        if (cancelFlag.get()) {
                            // Outer catch below handles cleanup + broadcast uniformly.
                            throw new IOException("Upload cancelled: " + fname);
                        }

                        int avail = pending + len;
                        int idx   = indexOf(buf, 0, avail, delim);

                        if (idx >= 0) {
                            int w = idx > 2 ? idx - 2 : 0;
                            if (w > 0) { fos.write(buf, 0, w); written += w; }
                            ended = true; // the trailing "--" marker is read AFTER this try block —
                                          // see below. It must NOT be inside this try: a hiccup
                                          // reading those two harmless bytes right at the very end
                                          // used to be treated as a cancellation, deleting an
                                          // already-fully-written upload.
                            // Anything already read into buf past the boundary itself
                            // (the "--" end marker, or "\r\n" + the next part's headers)
                            // must go back onto the stream — it was already consumed
                            // from the socket, so simply forgetting about it here would
                            // make the code below block waiting for bytes that will
                            // never arrive.
                            int leftoverStart = idx + delim.length;
                            int leftoverLen = avail - leftoverStart;
                            if (leftoverLen > 0) bis.unread(buf, leftoverStart, leftoverLen);
                        } else {
                            int safe = avail - (delim.length - 1);
                            if (safe > 0) {
                                fos.write(buf, 0, safe);
                                written += safe;
                                System.arraycopy(buf, safe, buf, 0, avail - safe);
                                pending = avail - safe;
                            } else {
                                pending = avail;
                            }
                        }

                        if (totalSize > 524288 && written - lastBC >= INTERVAL) {
                            lastBC = written;
                            long rep = totalSize > 0 ? totalSize : written;
                            SSEManager.getInstance().broadcast("upload_progress",
                                    progressJson(fname, written, rep, false));
                        }
                    }
                } catch (IOException e) {
                    // Covers the sender aborting on their own (e.g. the browser's
                    // own xhr.abort()) — same cleanup as an explicit app-side cancel.
                    tmpFile.delete();
                    markUploadFinished(fname, false);
                    SSEManager.getInstance().broadcast("upload_progress", cancelledJson(fname));
                    throw e;
                } catch (RuntimeException e) {
                    tmpFile.delete();
                    markUploadFinished(fname, false);
                    throw e;
                } finally {
                    try { fos.close(); } catch (IOException ignored) {}
                    uploadCancelFlags.remove(fname);
                }

                if (!ended) { tmpFile.delete(); markUploadFinished(fname, false); return; }

                // Best-effort read of the trailing "--" (marks the final part of the
                // multipart body). The file content itself is already fully written
                // and safe at this point — a failure here must not delete it or be
                // reported as a cancellation; worst case we just assume this was
                // the last part (isLast defaults to true = stop, the safe choice).
                try {
                    int b1 = bis.read(), b2 = bis.read();
                    isLast = (b1 == '-' && b2 == '-');
                } catch (IOException ignored) { isLast = true; }

                tmpFile.renameTo(outFile);
                // After the rename and the fos.close() above, never before:
                // a download following the temp file only finishes cleanly
                // once it sees this, so everything must already be on disk.
                markUploadFinished(fname, true);
                SSEManager.getInstance().broadcast("upload_progress",
                        progressJson(fname, written, written, true));

                if (isLast) return;
            }
        }

        private String progressJson(String f, long loaded, long total, boolean done) {
            return "{\"filename\":\"" + escapeJson(f) +
                   "\",\"loaded\":"  + loaded +
                   ",\"total\":"     + total  +
                   ",\"done\":"      + done   + "}";
        }

        private String cancelledJson(String f) {
            return "{\"filename\":\"" + escapeJson(f) +
                   "\",\"cancelled\":true,\"done\":true}";
        }

        // =================================================================
        //  DOWNLOAD — headers flushed immediately so browser starts timing,
        //             512 KB read buffer for high throughput
        // =================================================================
        private void serveCert(OutputStream out, boolean keepAlive) throws IOException {
            byte[] pem = certPem;
            if (pem == null) { send404(out, keepAlive); return; }
            byte[] hdr = ("HTTP/1.1 200 OK\r\n" +
                    "Content-Type: application/x-x509-ca-cert\r\n" +
                    "Content-Disposition: attachment; filename=\"EMWebShare.crt\"\r\n" +
                    "Content-Length: " + pem.length + "\r\n" +
                    "Cache-Control: no-cache\r\n" +
                    "Connection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes("UTF-8");
            out.write(hdr);
            out.write(pem);
            out.flush();
        }

        /** A single parsed byte range from a Range request header. */
        private final class ByteRange {
            final long start, end; // inclusive on both ends
            ByteRange(long start, long end) { this.start = start; this.end = end; }
        }

        /**
         * Parses a "Range: bytes=..." header against the known file size.
         * Only the first range is honored on a multi-range request (e.g.
         * "bytes=0-99,200-299") — genuinely multi-range responses need a
         * multipart/byteranges body, which browsers essentially never
         * actually send for simple resume/seek use, so it's not worth the
         * added complexity here. Returns null for anything unsatisfiable
         * (caller responds 416 in that case) or if there's no Range header
         * at all (caller then just serves the whole file normally).
         */
        private ByteRange parseRange(String rangeHeader, long fileSize) {
            if (rangeHeader == null || fileSize <= 0) return null;
            String spec = rangeHeader.trim();
            if (!spec.startsWith("bytes=")) return null;
            spec = spec.substring(6).trim();
            int comma = spec.indexOf(',');
            if (comma >= 0) spec = spec.substring(0, comma).trim();
            int dash = spec.indexOf('-');
            if (dash < 0) return null;
            String startStr = spec.substring(0, dash).trim();
            String endStr   = spec.substring(dash + 1).trim();
            long start, end;
            try {
                if (startStr.isEmpty()) {
                    if (endStr.isEmpty()) return null;
                    long suffixLen = Long.parseLong(endStr); // "bytes=-500" — last 500 bytes
                    if (suffixLen <= 0) return null;
                    start = Math.max(0, fileSize - suffixLen);
                    end = fileSize - 1;
                } else {
                    start = Long.parseLong(startStr);
                    end = endStr.isEmpty() ? fileSize - 1 : Long.parseLong(endStr);
                }
            } catch (NumberFormatException e) { return null; }
            if (start < 0 || end < start || start >= fileSize) return null; // unsatisfiable
            if (end > fileSize - 1) end = fileSize - 1;
            return new ByteRange(start, end);
        }

        /**
         * Streams a file that is STILL BEING UPLOADED: reads its growing
         * .emws_tmp file and sends whatever has arrived so far, then waits
         * for more, until the upload finishes. The final size isn't known
         * yet, so it goes out as chunked transfer encoding (no
         * Content-Length) — the browser just shows a download of unknown
         * size. If the upload gets cancelled or fails partway, the
         * connection is dropped WITHOUT the terminating chunk, which makes
         * the browser mark the download as failed instead of quietly saving
         * a truncated file as if it were complete.
         */
        private void serveGrowingFile(OutputStream out, File file, FileInputStream fis,
                                      UploadState st, boolean keepAlive) throws IOException {
            try {
                String hdr = "HTTP/1.1 200 OK\r\n" +
                        "Content-Type: application/octet-stream\r\n" +
                        "Content-Disposition: attachment; filename=\"" + escapeJson(file.getName()) + "\"\r\n" +
                        "Transfer-Encoding: chunked\r\n" +
                        "Cache-Control: no-cache\r\n" +
                        "Connection: " + connHeader(keepAlive) + "\r\n\r\n";
                out.write(hdr.getBytes("UTF-8"));
                out.flush();

                byte[] buf = new byte[262144];
                long lastProgress = System.currentTimeMillis();
                while (true) {
                    // Snapshot the state BEFORE the read: if it says "finished",
                    // everything was written before that moment, so the read
                    // right after is guaranteed to see all of it — reading
                    // first and checking state second could miss the last bytes.
                    int snap = st.state;
                    int n = fis.read(buf);
                    if (n > 0) {
                        out.write((Integer.toHexString(n) + "\r\n").getBytes("US-ASCII"));
                        out.write(buf, 0, n);
                        out.write("\r\n".getBytes("US-ASCII"));
                        out.flush();
                        lastProgress = System.currentTimeMillis();
                        continue;
                    }
                    if (snap == 1) break; // upload finished and we've read it all
                    if (snap == 2) throw new IOException("Upload ended before finishing: " + file.getName());
                    if (System.currentTimeMillis() - lastProgress > 60000) {
                        throw new IOException("In-progress upload stalled: " + file.getName());
                    }
                    try { Thread.sleep(50); } catch (InterruptedException ie) {
                        throw new IOException("transfer interrupted", ie);
                    }
                }
                out.write("0\r\n\r\n".getBytes("US-ASCII"));
                out.flush();
            } finally {
                try { fis.close(); } catch (IOException ignored) {}
            }
        }

        private void serveFileStream(OutputStream out, File file, boolean keepAlive, String rangeHeader) throws IOException {
            // Not there as a finished file — but it may be mid-upload.
            if (file != null && !file.exists()) {
                UploadState st = inProgress.get(file.getName());
                if (st != null) {
                    FileInputStream gfis = null;
                    try { gfis = new FileInputStream(new File(file.getParentFile(), file.getName() + ".emws_tmp")); }
                    catch (FileNotFoundException ignored) {
                        // Finished and renamed in the instant between the two
                        // checks — falls through to the normal path below,
                        // where the final file now exists.
                    }
                    if (gfis != null) { serveGrowingFile(out, file, gfis, st, keepAlive); return; }
                }
            }

            if (file == null || !file.exists() || !file.isFile()
                    || file.getName().endsWith(".emws_tmp")) { send404(out, keepAlive); return; }

            long fileSize = file.length();
            boolean rangeRequested = rangeHeader != null;
            ByteRange range = rangeRequested ? parseRange(rangeHeader, fileSize) : null;

            if (rangeRequested && range == null) {
                // Malformed or out-of-bounds range — RFC 7233 says respond 416,
                // not silently fall back to the full file.
                byte[] hdr = ("HTTP/1.1 416 Range Not Satisfiable\r\n" +
                        "Content-Range: bytes */" + fileSize + "\r\n" +
                        "Content-Length: 0\r\n" +
                        "Connection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes("UTF-8");
                out.write(hdr); out.flush();
                return;
            }

            long start  = range != null ? range.start : 0;
            long end    = range != null ? range.end   : fileSize - 1;
            long length = end - start + 1;

            // Send headers first and flush — the browser needs Content-Length
            // before the first byte to compute download progress correctly.
            StringBuilder hdr = new StringBuilder();
            if (range != null) {
                hdr.append("HTTP/1.1 206 Partial Content\r\n")
                   .append("Content-Range: bytes ").append(start).append('-').append(end)
                   .append('/').append(fileSize).append("\r\n");
            } else {
                hdr.append("HTTP/1.1 200 OK\r\n");
            }
            hdr.append("Content-Type: application/octet-stream\r\n")
               .append("Content-Disposition: attachment; filename=\"")
                    .append(escapeJson(file.getName())).append("\"\r\n")
               // Advertised on every response (not just 206s) so the browser's
               // own download manager knows up front that resuming an
               // interrupted download is possible, instead of only finding
               // out if it happens to ask.
               .append("Accept-Ranges: bytes\r\n")
               .append("Content-Length: ").append(length).append("\r\n")
               .append("Cache-Control: no-cache\r\n")
               .append("Connection: ").append(connHeader(keepAlive)).append("\r\n\r\n");
            out.write(hdr.toString().getBytes("UTF-8"));
            out.flush(); // ← critical: ensures browser receives length before data

            FileInputStream fis = new FileInputStream(file);
            try {
                // isTls, not socket.getChannel() alone: the raw socket stays
                // channel-backed even after being wrapped in an SSLSocket for
                // this connection, but zero-copy transferTo() would write
                // straight past the TLS layer entirely — sending file bytes
                // in the clear on a connection the client believes is
                // encrypted. isTls is what actually reflects whether that
                // wrapping happened for THIS connection.
                SocketChannel sc = isTls ? null : socket.getChannel();
                if (sc != null) {
                    // Zero-copy path: kernel sendfile(), no userspace buffer copies.
                    // transferTo(position, count, target) natively supports an
                    // arbitrary starting offset, so a ranged request costs
                    // nothing extra here — no manual seeking needed.
                    FileChannel fc = fis.getChannel();
                    long pos = start, endExclusive = end + 1;
                    long stallStart = -1;
                    while (pos < endExclusive) {
                        long n = fc.transferTo(pos, endExclusive - pos, sc);
                        if (n > 0) { pos += n; stallStart = -1; continue; }
                        // n == 0 can happen if the socket send buffer is momentarily
                        // full (slow client) — that's normal backpressure. But if it
                        // NEVER recovers (client stopped reading entirely, e.g. a
                        // browser-side hiccup), retrying forever burns CPU in a tight
                        // loop and leaks the connection — the download just sits at
                        // 99% forever with no feedback. Give up after 30s of zero
                        // progress instead: closes the connection, which the client
                        // already correctly reports as a failed download.
                        if (stallStart < 0) stallStart = System.currentTimeMillis();
                        else if (System.currentTimeMillis() - stallStart > 30000) {
                            throw new IOException("Download stalled (client stopped reading): " + file.getName());
                        }
                        try { Thread.sleep(5); } catch (InterruptedException ie) {
                            throw new IOException("transfer interrupted", ie);
                        }
                    }
                } else {
                    // Buffered fallback — always used over HTTPS (SSLSocket is
                    // never channel-backed, so zero-copy transferTo() can't
                    // apply there), and kept as a safety net for plain HTTP too.
                    if (start > 0) {
                        long skipped = 0;
                        while (skipped < start) {
                            long s = fis.skip(start - skipped);
                            if (s <= 0) break; // real files always honor skip(); this just avoids ever looping forever
                            skipped += s;
                        }
                    }
                    byte[] buf = new byte[BUF];
                    long remaining = length;
                    while (remaining > 0) {
                        int len = fis.read(buf, 0, (int) Math.min(buf.length, remaining));
                        if (len == -1) break;
                        out.write(buf, 0, len);
                        remaining -= len;
                    }
                }
            } finally { try { fis.close(); } catch (IOException ignored) {} }
            out.flush();
        }

        // =================================================================
        //  CHAT
        // =================================================================
        private void handleChatPost(OutputStream out, String body, boolean keepAlive) throws IOException {
            String username = extractJsonStr(body, "username");
            String message  = extractJsonStr(body, "message");
            if (!postChatMessage(username, message)) { send400(out, keepAlive); return; }
            send200(out, keepAlive);
        }

        private void sendChatHistory(OutputStream out, String path, boolean keepAlive) throws IOException {
            int offset = 0;
            try { String o = getQueryParam(path, "offset");
                  if (o != null) offset = Integer.parseInt(o); }
            catch (Exception ignored) {}

            byte[] data = getChatHistoryJson(offset).getBytes("UTF-8");
            out.write(("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n" +
                    "Content-Length: " + data.length + "\r\nConnection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes());
            out.write(data); out.flush();
        }

        // =================================================================
        //  SSE — keepalive uses SSEClient.ping() for synchronized writes
        // =================================================================
        private void handleSSE(OutputStream out) throws IOException {
            out.write(("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n" +
                    "Cache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n").getBytes());
            out.flush();
            SSEManager.SSEClient client = new SSEManager.SSEClient(out);
            SSEManager.getInstance().addClient(client);
            try {
                while (running) {
                    try { Thread.sleep(20000); } catch (InterruptedException e) { break; }
                    client.ping();
                }
            } catch (Exception ignored) {
            } finally { SSEManager.getInstance().removeClient(client); }
        }

        // =================================================================
        //  HELPERS
        // =================================================================
        private String readLine(InputStream in) throws IOException {
            ByteArrayOutputStream bos = new ByteArrayOutputStream(256);
            int prev = -1, b;
            while ((b = in.read()) != -1) {
                if (b == '\n') {
                    byte[] d = bos.toByteArray();
                    return new String(d, 0, (prev == '\r') ? d.length - 1 : d.length, "UTF-8");
                }
                bos.write(b); prev = b;
            }
            return new String(bos.toByteArray(), "UTF-8");
        }

        private void serveAsset(OutputStream out, String assetPath, String mime, boolean keepAlive)
                throws IOException {
            InputStream is = null;
            try {
                is = assets.open(assetPath);
                byte[] data = readFully(is);
                out.write(("HTTP/1.1 200 OK\r\nContent-Type: " + mime +
                        "\r\nContent-Length: " + data.length +
                        "\r\nConnection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes());
                out.write(data); out.flush();
            } catch (Exception e) { send404(out, keepAlive); }
            finally { if (is != null) try { is.close(); } catch (IOException ignored) {} }
        }

        private void sendJsonFileList(OutputStream out, boolean keepAlive) throws IOException {
            File[] files = cacheDir.listFiles();
            StringBuilder json = new StringBuilder("[");
            if (files != null) {
                Arrays.sort(files, new Comparator<File>() {
                    public int compare(File a, File b) {
                        return Long.compare(a.lastModified(), b.lastModified());
                    }
                });
                boolean first = true;
                for (File f : files) {
                    if (!f.isFile()) continue;
                    String name = f.getName();
                    boolean uploading = false;
                    if (name.endsWith(".emws_tmp")) {
                        // Only shown while it's a registered, still-running
                        // upload (a leftover tmp from a crash stays hidden),
                        // and not when a finished copy of that name already
                        // exists — that would put two rows with one name in
                        // the list.
                        String base = name.substring(0, name.length() - ".emws_tmp".length());
                        if (!inProgress.containsKey(base) || new File(cacheDir, base).exists()) continue;
                        name = base;
                        uploading = true;
                    }
                    if (!first) json.append(",");
                    json.append("{\"name\":\"").append(escapeJson(name))
                        .append("\",\"size\":").append(f.length());
                    if (uploading) json.append(",\"uploading\":true");
                    json.append("}");
                    first = false;
                }
            }
            json.append("]");
            byte[] data = json.toString().getBytes("UTF-8");
            out.write(("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n" +
                    "Content-Length: " + data.length + "\r\nConnection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes());
            out.write(data); out.flush();
        }

        private void skipToBoundary(InputStream in, byte[] boundary) throws IOException {
            byte[] buf = new byte[8192]; int len;
            while ((len = in.read(buf)) != -1)
                if (indexOf(buf, 0, len, boundary) >= 0) return;
        }

        private String extractFilename(String headers) {
            int s = headers.indexOf("filename=\"");
            if (s < 0) return null; s += 10;
            int e = headers.indexOf("\"", s);
            return e < 0 ? null : headers.substring(s, e);
        }

        private int indexOf(byte[] arr, int off, int len, byte[] target) {
            outer:
            for (int i = off; i <= off + len - target.length; i++) {
                for (int j = 0; j < target.length; j++)
                    if (arr[i + j] != target[j]) continue outer;
                return i - off;
            }
            return -1;
        }

        private byte[] readFully(InputStream in) throws IOException {
            ByteArrayOutputStream bos = new ByteArrayOutputStream(4096);
            byte[] buf = new byte[BUF]; int len;
            while ((len = in.read(buf)) != -1) bos.write(buf, 0, len);
            return bos.toByteArray();
        }

        private String getQueryParam(String path, String key) {
            int qm = path.indexOf('?'); if (qm < 0) return null;
            for (String p : path.substring(qm + 1).split("&")) {
                int eq = p.indexOf('=');
                if (eq > 0 && p.substring(0, eq).equals(key))
                    try { return URLDecoder.decode(p.substring(eq + 1), "UTF-8"); }
                    catch (Exception e) { return p.substring(eq + 1); }
            }
            return null;
        }

        private byte[] readFully2(InputStream in, int len) throws IOException {
            byte[] buf = new byte[len]; int r = 0;
            while (r < len) { int n = in.read(buf, r, len - r); if (n < 0) break; r += n; }
            return Arrays.copyOf(buf, r);
        }

        private void send200(OutputStream o, boolean keepAlive) throws IOException {
            o.write(("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes()); }
        private void send400(OutputStream o, boolean keepAlive) throws IOException {
            o.write(("HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes()); }
        private void send401(OutputStream o, boolean keepAlive) throws IOException {
            o.write(("HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes()); }
        private void send404(OutputStream o, boolean keepAlive) throws IOException {
            o.write(("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: " + connHeader(keepAlive) + "\r\n\r\n").getBytes()); }

        private String connHeader(boolean keepAlive) { return keepAlive ? "keep-alive" : "close"; }
    }
}
