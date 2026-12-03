package com.FC.EmWebShare;

import java.io.*;
import java.util.*;
import java.util.concurrent.*;

/**
 * Thread-safe SSE broadcaster.
 * Each client's send runs as its own task on a cached thread pool — not a
 * single shared thread. Plain socket writes have no timeout, so a single
 * slow or unresponsive client could otherwise block delivery to every other
 * client queued behind it.
 * Writes to each client's OutputStream are synchronized so keepalive pings
 * and event data never interleave.
 */
public class SSEManager {
    private static SSEManager instance;

    // Use CopyOnWrite so iteration never needs to hold a lock
    private final List<SSEClient> clients =
            new CopyOnWriteArrayList<>();

    // Cached pool: each broadcast dispatches one task per client, so a slow
    // write to one client can never delay delivery to any other.
    private final ExecutorService sender = Executors.newCachedThreadPool();

    /**
     * For code running in the SAME process as this server (MainActivity)
     * that wants to know about broadcasts without actually being a network
     * client — no socket, no TLS handshake, no TCP stack at all for
     * something that was never really "network" traffic in the first
     * place, just one part of the app hearing from another part of itself.
     */
    public interface Listener { void onEvent(String event, String data); }
    private final List<Listener> localListeners = new CopyOnWriteArrayList<>();
    public void addListener(Listener l) { localListeners.add(l); }
    public void removeListener(Listener l) { localListeners.remove(l); }

    public static synchronized SSEManager getInstance() {
        if (instance == null) instance = new SSEManager();
        return instance;
    }

    public void addClient(SSEClient c)    { clients.add(c); }
    public void removeClient(SSEClient c) { clients.remove(c); }

    /** Non-blocking broadcast — caller returns immediately. */
    public void broadcast(final String event, final String data) {
        for (final SSEClient c : clients) {
            sender.execute(new Runnable() {
                public void run() {
                    try { c.send(event, data); }
                    catch (Exception e) {
                        // Broad catch, not just IOException: a shutdown/interrupt
                        // race on a channel-backed socket (our plain-HTTP path
                        // uses ServerSocketChannel for zero-copy downloads) can
                        // throw an unchecked exception here. Letting that escape
                        // this worker thread uncaught would crash the whole app —
                        // Android kills the process for an unhandled exception on
                        // ANY thread, not just the UI thread.
                        clients.remove(c);
                    }
                }
            });
        }
        // Called directly on the caller's own thread, not via the executor
        // above — there's no socket write here to worry about blocking on,
        // and MainActivity's own listener already does its own UI-thread
        // marshaling internally, so adding another thread hop would just be
        // more of the exact overhead this mechanism exists to avoid.
        for (Listener l : localListeners) {
            try { l.onEvent(event, data); } catch (Exception ignored) {}
        }
    }

    /**
     * Closes and forgets every connected client. Deliberately does NOT touch
     * the sender executor — this class is a singleton that outlives any one
     * HttpServer instance (getInstance() always returns the same object), so
     * shutting the executor down here would permanently kill it: the next
     * time the server starts, every broadcast() call would throw
     * RejectedExecutionException and silently fail forever, since nothing
     * ever recreates it.
     */
    public void shutdown() {
        List<SSEClient> toClose = new ArrayList<>(clients);
        clients.clear();
        for (SSEClient c : toClose) c.closeQuietly();
    }

    // ----------------------------------------------------------------
    public static class SSEClient {
        private final OutputStream out;
        SSEClient(OutputStream out) { this.out = out; }

        /** Synchronized so keepalive and broadcast bytes never mix. */
        void send(String event, String data) throws IOException {
            byte[] msg = ("event: " + event + "\ndata: " + data + "\n\n")
                    .getBytes("UTF-8");
            synchronized (out) {
                out.write(msg);
                out.flush();
            }
        }

        /** Keepalive ping — must also hold the same lock. */
        void ping() throws IOException {
            synchronized (out) {
                out.write(": keepalive\n\n".getBytes("UTF-8"));
                out.flush();
            }
        }

        void closeQuietly() {
            synchronized (out) { try { out.close(); } catch (Exception ignored) {} }
        }
    }
}