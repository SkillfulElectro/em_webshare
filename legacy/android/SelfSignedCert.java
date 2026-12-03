package com.FC.EmWebShare;

import android.content.Context;
import java.io.*;
import java.math.BigInteger;
import java.security.*;
import java.security.cert.Certificate;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.security.spec.PKCS8EncodedKeySpec;
import java.text.SimpleDateFormat;
import java.util.*;
import javax.net.ssl.KeyManagerFactory;
import javax.net.ssl.SSLContext;

/**
 * Builds TLS certificates entirely on-device, using only the standard
 * java.security / javax.net.ssl APIs — no external crypto library.
 *
 * Android's SDK can PARSE an X.509 certificate (CertificateFactory,
 * X509Certificate) but has no public API to BUILD/sign one — that's normally
 * a library's job (e.g. Bouncy Castle). Since external libraries are off the
 * table here, this class hand-encodes the certificate's ASN.1/DER byte
 * structure directly, following RFC 5280. It's low-level, but the format is
 * fully documented and fixed, so it doesn't need a library to produce —
 * just careful byte-by-byte construction.
 *
 * TWO-TIER STRUCTURE (root CA + leaf), not a single self-signed cert:
 *
 * A single self-signed certificate can't be installed via Android's
 * "Install a certificate > CA certificate" screen the way you'd expect —
 * that screen specifically wants something whose Basic Constraints say
 * cA:TRUE (a genuine certificate authority, whose whole purpose is signing
 * OTHER certificates), and errors out asking for a private key when handed
 * a normal server certificate (cA:FALSE) instead, which is a very confusing
 * message for something that has nothing to do with a private key at all.
 *
 * So instead:
 *  - a ROOT CA (cA:TRUE, self-signed, no SAN, long-lived) is generated once
 *    and essentially never regenerated. This is the ONLY thing that ever
 *    needs installing as trusted, and only ever needs doing once.
 *  - a LEAF certificate (cA:FALSE, has the phone's current IP as its SAN)
 *    is generated and SIGNED BY the root, not self-signed. This is what
 *    the TLS server actually presents. It's cheap to regenerate (e.g. the
 *    phone joins a different WiFi network) because clients validate it by
 *    checking it chains up to the already-trusted root — no reinstall ever
 *    needed for a leaf regeneration, only if the root itself ever changes.
 *
 * The root and leaf are each cached as two small raw files (the cert's DER
 * bytes, and the private key's PKCS8 DER bytes) in the app's private
 * storage — deliberately NOT as a password-protected PKCS12 keystore file.
 * PKCS12's store()/load() round-trip does real password-based key
 * derivation (PBE) every single time, by design, for security when a file
 * might be copied elsewhere — but these files never leave app-sandboxed
 * storage, so that cost buys nothing here and was making even a pure
 * cache-hit (nothing to generate, just reusing what's already there) take
 * a noticeable moment. Raw DER/PKCS8 parsing has no such cost. A KeyStore
 * is still built where the platform APIs require one (KeyManagerFactory,
 * TrustManagerFactory), but only ever in-memory via load(null, null) —
 * never serialized to or from a stream, so it never pays that PBE cost.
 *
 * RSA key generation itself is the one unavoidably slow part (roughly
 * ~100ms-2s depending on the phone), but that only happens once ever for
 * the root, and occasionally for the leaf (e.g. the phone's IP changes) —
 * always call these from a background thread, never the UI thread.
 */
public class SelfSignedCert {

    private static final String ROOT_CERT_FILE = "emws_root_cert.der";
    private static final String ROOT_KEY_FILE  = "emws_root_key.der";
    private static final String LEAF_CERT_FILE = "emws_leaf_cert.der";
    private static final String LEAF_KEY_FILE  = "emws_leaf_key.der";
    private static final char[] KS_PASSWORD = "emwebshare".toCharArray(); // only used for transient in-memory KeyStores below — never serialized, so this costs nothing
    private static final String ROOT_ALIAS = "emwebshare-root";
    private static final String LEAF_ALIAS = "emwebshare-leaf";
    private static final String ROOT_CN = "EMWebShare Root CA";
    private static final String LEAF_CN = "EMWebShare";

    // Root is long-lived on purpose — the whole point is you install it
    // once and never touch it again. Leaf validity matters much less since
    // it's silently regenerated as needed; kept the same for simplicity.
    private static final long VALIDITY_DAYS = 3650; // ~10 years

    /**
     * Prepares everything a server session needs in one pass: loads (or
     * generates) the root and leaf exactly once each, then derives the
     * server SSLContext and the exportable PEM string from those same
     * in-memory objects — instead of reloading the root/leaf KeyStore files
     * from disk twice separately (parsing a PKCS12 file involves real
     * cryptographic work, not just a file read; doing that twice back to
     * back on every server start was pure waste and part of why "Preparing
     * HTTPS certificate" used to feel slower than it needed to be).
     * MUST be called off the UI thread.
     */
    public static final class Bundle {
        public final SSLContext serverContext;
        public final String pem;
        Bundle(SSLContext serverContext, String pem) {
            this.serverContext = serverContext;
            this.pem = pem;
        }
    }

    public static Bundle prepare(Context context, String currentIp) throws Exception {
        KeyCert root = loadOrGenerateRoot(context);
        KeyCert leaf = loadOrGenerateLeaf(context, currentIp, root.cert, root.key);

        KeyStore serverKs = KeyStore.getInstance("PKCS12");
        serverKs.load(null, null); // empty, in-memory only — never serialized, so no PBE cost
        serverKs.setKeyEntry(LEAF_ALIAS, leaf.key, KS_PASSWORD, new Certificate[]{leaf.cert, root.cert});
        KeyManagerFactory kmf = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm());
        kmf.init(serverKs, KS_PASSWORD);
        SSLContext serverCtx = newTlsContext();
        serverCtx.init(kmf.getKeyManagers(), null, new SecureRandom());

        return new Bundle(serverCtx, toPem(root.cert.getEncoded()));
    }

    private static String toPem(byte[] der) {
        String b64 = android.util.Base64.encodeToString(der, android.util.Base64.NO_WRAP);
        StringBuilder sb = new StringBuilder();
        sb.append("-----BEGIN CERTIFICATE-----\n");
        for (int i = 0; i < b64.length(); i += 64) {
            sb.append(b64, i, Math.min(i + 64, b64.length())).append('\n');
        }
        sb.append("-----END CERTIFICATE-----\n");
        return sb.toString();
    }

    /**
     * Returns an SSLContext ready to hand to an SSLServerSocketFactory —
     * the leaf certificate's private key, with a chain of [leaf, root] so
     * clients can validate the leaf against the root they trust. Reuses
     * cached certs where still valid, generating whatever's missing/stale.
     * Prefer prepare() when you also need the client-trust context and/or
     * PEM in the same call — this remains for one-off callers that only
     * need a single piece.
     * MUST be called off the UI thread.
     */
    public static SSLContext getOrCreate(Context context, String currentIp) throws Exception {
        KeyCert root = loadOrGenerateRoot(context);
        KeyCert leaf = loadOrGenerateLeaf(context, currentIp, root.cert, root.key);

        KeyStore serverKs = KeyStore.getInstance("PKCS12");
        serverKs.load(null, null);
        serverKs.setKeyEntry(LEAF_ALIAS, leaf.key, KS_PASSWORD, new Certificate[]{leaf.cert, root.cert});

        KeyManagerFactory kmf = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm());
        kmf.init(serverKs, KS_PASSWORD);
        SSLContext ctx = newTlsContext();
        ctx.init(kmf.getKeyManagers(), null, new SecureRandom());
        return ctx;
    }

    /**
     * Returns the ROOT CA certificate in PEM format (base64 text between
     * -----BEGIN CERTIFICATE----- / -----END CERTIFICATE----- markers) —
     * this is the form Android's "Install a certificate > CA certificate"
     * screen most reliably recognizes; raw binary DER under a .crt
     * extension has been reported to trip up that screen on some Android
     * versions even with cA:TRUE set correctly. Use this for anything
     * meant to be installed/opened by a person; getCertDer() (raw DER)
     * remains available for anything that consumes the bytes programmatically.
     */
    public static String getCertPem(Context context, String currentIp) throws Exception {
        return toPem(getCertDer(context, currentIp));
    }

    /**
     * Returns the raw DER bytes of the ROOT CA certificate (the public part
     * only — never any private key). Generates the root first if none
     * exists yet. MUST be called off the UI thread.
     */
    public static byte[] getCertDer(Context context, String currentIp) throws Exception {
        return loadOrGenerateRoot(context).cert.getEncoded();
    }

    /**
     * Deletes the cached leaf and immediately generates a fresh one signed
     * by the existing root, rather than leaving it to happen lazily next
     * time getOrCreate()/prepare() is called. Root is left untouched.
     *
     * Note for anyone testing this: if the root CA is already installed as
     * trusted on a device, a freshly-regenerated leaf will chain to that
     * same trusted root and connect with NO new browser warning — that's
     * correct, expected behavior (the whole point of splitting root/leaf),
     * not a sign that regeneration silently failed.
     * MUST be called off the UI thread.
     */
    public static void regenerateLeaf(Context context, String currentIp) throws Exception {
        deleteCache(context);
        KeyCert root = loadOrGenerateRoot(context);
        loadOrGenerateLeaf(context, currentIp, root.cert, root.key); // cache was just cleared, so this really does regenerate
    }

    /**
     * Deletes ONLY the cached leaf certificate/key, forcing a fresh one on
     * next use. Deliberately leaves the root CA untouched — regenerating
     * the root would mean anyone who already installed it as trusted has
     * to do that all over again, which defeats the entire point of
     * splitting the two apart. Cheap and safe to call from the UI thread —
     * this itself does no crypto work, it's just two file deletes; the
     * actual regeneration happens lazily on whichever background thread
     * next asks for a leaf.
     */
    public static void deleteCache(Context context) {
        new File(context.getFilesDir(), LEAF_CERT_FILE).delete();
        new File(context.getFilesDir(), LEAF_KEY_FILE).delete();
    }

    private static SSLContext newTlsContext() throws NoSuchAlgorithmException {
        try {
            return SSLContext.getInstance("TLSv1.3"); // API 29+ (Android 10+)
        } catch (NoSuchAlgorithmException e) {
            return SSLContext.getInstance("TLS"); // falls back to whatever the platform negotiates (TLS 1.2+)
        }
    }

    // ---------------------------------------------------------------
    //  Root CA — cache load / generate (never IP-dependent)
    // ---------------------------------------------------------------

    private static final class KeyCert {
        final PrivateKey key;
        final X509Certificate cert;
        KeyCert(PrivateKey key, X509Certificate cert) { this.key = key; this.cert = cert; }
    }

    private static KeyCert loadOrGenerateRoot(Context context) throws Exception {
        KeyCert cached = tryLoadRoot(context);
        if (cached != null) return cached;

        KeyPairGenerator kpg = KeyPairGenerator.getInstance("RSA");
        kpg.initialize(2048);
        KeyPair rootKp = kpg.generateKeyPair();

        byte[] der = buildCertDer(
                rootKp.getPublic(), rootKp.getPrivate(), // self-signed: subject key == signing key
                ROOT_CN, ROOT_CN, true, null);
        CertificateFactory cf = CertificateFactory.getInstance("X.509");
        X509Certificate rootCert = (X509Certificate) cf.generateCertificate(new ByteArrayInputStream(der));

        writeFile(context, ROOT_CERT_FILE, rootCert.getEncoded());
        writeFile(context, ROOT_KEY_FILE, rootKp.getPrivate().getEncoded()); // PKCS8 DER — RSA PrivateKey's native encoding, no wrapping needed
        return new KeyCert(rootKp.getPrivate(), rootCert);
    }

    private static KeyCert tryLoadRoot(Context context) {
        try {
            byte[] certBytes = readFile(context, ROOT_CERT_FILE);
            byte[] keyBytes  = readFile(context, ROOT_KEY_FILE);
            if (certBytes == null || keyBytes == null) return null;

            CertificateFactory cf = CertificateFactory.getInstance("X.509");
            X509Certificate cert = (X509Certificate) cf.generateCertificate(new ByteArrayInputStream(certBytes));

            long thirtyDaysMs = 30L * 24 * 60 * 60 * 1000;
            if (cert.getNotAfter().getTime() - System.currentTimeMillis() < thirtyDaysMs) return null;

            KeyFactory kf = KeyFactory.getInstance("RSA");
            PrivateKey key = kf.generatePrivate(new PKCS8EncodedKeySpec(keyBytes));
            return new KeyCert(key, cert);
        } catch (Exception e) {
            return null; // any problem reading the cache — just regenerate
        }
    }

    // ---------------------------------------------------------------
    //  Leaf — cache load / generate (IP-dependent, signed by root)
    // ---------------------------------------------------------------

    private static KeyCert loadOrGenerateLeaf(Context context, String currentIp,
                                               X509Certificate rootCert, PrivateKey rootKey) throws Exception {
        KeyCert cached = tryLoadLeaf(context, currentIp);
        if (cached != null) return cached;

        KeyPairGenerator kpg = KeyPairGenerator.getInstance("RSA");
        kpg.initialize(2048);
        KeyPair leafKp = kpg.generateKeyPair();

        byte[] der = buildCertDer(
                leafKp.getPublic(), rootKey, // signed BY the root's key, not its own
                ROOT_CN, LEAF_CN, false, currentIp);
        CertificateFactory cf = CertificateFactory.getInstance("X.509");
        X509Certificate leafCert = (X509Certificate) cf.generateCertificate(new ByteArrayInputStream(der));

        writeFile(context, LEAF_CERT_FILE, leafCert.getEncoded());
        writeFile(context, LEAF_KEY_FILE, leafKp.getPrivate().getEncoded());
        return new KeyCert(leafKp.getPrivate(), leafCert);
    }

    private static KeyCert tryLoadLeaf(Context context, String currentIp) {
        try {
            byte[] certBytes = readFile(context, LEAF_CERT_FILE);
            byte[] keyBytes  = readFile(context, LEAF_KEY_FILE);
            if (certBytes == null || keyBytes == null) return null;

            CertificateFactory cf = CertificateFactory.getInstance("X.509");
            X509Certificate cert = (X509Certificate) cf.generateCertificate(new ByteArrayInputStream(certBytes));

            long thirtyDaysMs = 30L * 24 * 60 * 60 * 1000;
            if (cert.getNotAfter().getTime() - System.currentTimeMillis() < thirtyDaysMs) return null;

            // Does the cached leaf's Subject Alternative Name still list the
            // phone's CURRENT IP? If the phone joined a different network
            // since this leaf was made, the old IP won't validate for the
            // new one — needs a fresh leaf either way (the root is unaffected).
            Collection<List<?>> sans = cert.getSubjectAlternativeNames();
            if (sans == null) return null;
            boolean matches = false;
            for (List<?> entry : sans) {
                if (entry.size() >= 2 && Integer.valueOf(7).equals(entry.get(0))
                        && currentIp.equals(entry.get(1))) {
                    matches = true;
                    break;
                }
            }
            if (!matches) return null;

            KeyFactory kf = KeyFactory.getInstance("RSA");
            PrivateKey key = kf.generatePrivate(new PKCS8EncodedKeySpec(keyBytes));
            return new KeyCert(key, cert);
        } catch (Exception e) {
            return null;
        }
    }

    private static void writeFile(Context context, String name, byte[] data) throws IOException {
        FileOutputStream fos = new FileOutputStream(new File(context.getFilesDir(), name));
        try { fos.write(data); } finally { fos.close(); }
    }

    private static byte[] readFile(Context context, String name) throws IOException {
        File f = new File(context.getFilesDir(), name);
        if (!f.exists()) return null;
        FileInputStream fis = new FileInputStream(f);
        try {
            ByteArrayOutputStream bos = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int n;
            while ((n = fis.read(buf)) != -1) bos.write(buf, 0, n);
            return bos.toByteArray();
        } finally { fis.close(); }
    }

    // ---------------------------------------------------------------
    //  Certificate building (shared by root and leaf)
    // ---------------------------------------------------------------

    /**
     * Builds a DER-encoded X.509v3 certificate for subjectPublicKey, signed
     * by signingPrivateKey. For a self-signed root, subjectPublicKey and
     * signingPrivateKey come from the same KeyPair and issuerCN == subjectCN.
     * For a leaf, signingPrivateKey is the ROOT's private key and issuerCN
     * is the root's CN, while subjectPublicKey/subjectCN belong to the leaf.
     */
    private static byte[] buildCertDer(PublicKey subjectPublicKey, PrivateKey signingPrivateKey,
                                        String issuerCN, String subjectCN,
                                        boolean isCA, String sanIp) throws Exception {
        Date notBefore = new Date(System.currentTimeMillis() - 24L * 60 * 60 * 1000); // -1 day, avoids clock-skew rejection
        Date notAfter  = new Date(System.currentTimeMillis() + VALIDITY_DAYS * 24L * 60 * 60 * 1000);
        BigInteger serial = new BigInteger(63, new SecureRandom()); // random, always positive

        byte[] sigAlgId = derSeq(derOid("1.2.840.113549.1.1.11"), derNull()); // sha256WithRSAEncryption

        byte[] issuerName  = buildName(issuerCN);
        byte[] subjectName = buildName(subjectCN);
        byte[] validity = derSeq(derUtcTime(notBefore), derUtcTime(notAfter));
        byte[] spki = subjectPublicKey.getEncoded(); // Android's RSA PublicKey already IS a full DER SubjectPublicKeyInfo

        byte[] extList = sanIp != null
                ? concat(buildBasicConstraintsExt(isCA), buildSanExt(sanIp))
                : buildBasicConstraintsExt(isCA);
        byte[] extensions = derExplicit(3, derSeq(extList));

        byte[] tbs = derSeq(
                derExplicit(0, derInt(BigInteger.valueOf(2))), // version v3
                derInt(serial),
                sigAlgId,
                issuerName,
                validity,
                subjectName,
                spki,
                extensions
        );

        Signature signer = Signature.getInstance("SHA256withRSA");
        signer.initSign(signingPrivateKey);
        signer.update(tbs);
        byte[] signatureBytes = signer.sign();

        return derSeq(tbs, sigAlgId, derBitString(signatureBytes));
    }

    private static byte[] buildName(String cn) throws Exception {
        byte[] atv = derSeq(derOid("2.5.4.3"), derUtf8(cn)); // AttributeTypeAndValue: CN=cn
        return derSeq(derSet(atv)); // Name ::= RDNSequence ::= SEQUENCE OF SET OF AttributeTypeAndValue
    }

    private static byte[] buildBasicConstraintsExt(boolean isCA) throws Exception {
        byte[] value = derSeq(derBool(isCA)); // cA: TRUE for the root, FALSE for the leaf
        return derSeq(derOid("2.5.29.19"), derBool(true), derOctet(value)); // critical
    }

    private static byte[] buildSanExt(String ip) throws Exception {
        byte[] ipName        = derContextPrimitive(7, ipv4ToBytes(ip));
        byte[] loopbackName  = derContextPrimitive(7, ipv4ToBytes("127.0.0.1")); // the app's own internal calls always use this
        byte[] dnsName       = derContextPrimitive(2, "localhost".getBytes("US-ASCII")); // [2] dNSName
        byte[] value = ip.equals("127.0.0.1")
                ? derSeq(ipName, dnsName)
                : derSeq(ipName, loopbackName, dnsName);
        return derSeq(derOid("2.5.29.17"), derOctet(value)); // not critical
    }

    private static byte[] ipv4ToBytes(String ip) {
        String[] parts = ip.split("\\.");
        byte[] out = new byte[4];
        for (int i = 0; i < 4 && i < parts.length; i++) out[i] = (byte) Integer.parseInt(parts[i]);
        return out;
    }

    // ---------------------------------------------------------------
    //  Minimal ASN.1 DER encoding helpers (RFC 5280 / X.690)
    // ---------------------------------------------------------------

    private static byte[] derLen(int len) {
        if (len < 0x80) return new byte[]{(byte) len};
        int n = 0, t = len;
        while (t > 0) { n++; t >>= 8; }
        byte[] out = new byte[1 + n];
        out[0] = (byte) (0x80 | n);
        int l = len;
        for (int i = n; i >= 1; i--) { out[i] = (byte) (l & 0xFF); l >>= 8; }
        return out;
    }

    private static byte[] derTag(int tag, byte[] content) {
        byte[] len = derLen(content.length);
        byte[] out = new byte[1 + len.length + content.length];
        out[0] = (byte) tag;
        System.arraycopy(len, 0, out, 1, len.length);
        System.arraycopy(content, 0, out, 1 + len.length, content.length);
        return out;
    }

    private static byte[] concat(byte[]... parts) {
        int total = 0;
        for (byte[] p : parts) total += p.length;
        byte[] out = new byte[total];
        int pos = 0;
        for (byte[] p : parts) { System.arraycopy(p, 0, out, pos, p.length); pos += p.length; }
        return out;
    }

    private static byte[] derSeq(byte[]... parts) { return derTag(0x30, concat(parts)); }
    private static byte[] derSet(byte[]... parts) { return derTag(0x31, concat(parts)); }
    private static byte[] derInt(BigInteger n)    { return derTag(0x02, n.toByteArray()); }
    private static byte[] derBool(boolean b)      { return derTag(0x01, new byte[]{ b ? (byte) 0xFF : 0x00 }); }
    private static byte[] derNull()               { return derTag(0x05, new byte[0]); }
    private static byte[] derUtf8(String s) throws UnsupportedEncodingException {
        return derTag(0x0C, s.getBytes("UTF-8"));
    }
    private static byte[] derOctet(byte[] data)   { return derTag(0x04, data); }
    private static byte[] derExplicit(int tagNum, byte[] inner) { return derTag(0xA0 | tagNum, inner); }
    private static byte[] derContextPrimitive(int tagNum, byte[] content) { return derTag(0x80 | tagNum, content); }

    private static byte[] derBitString(byte[] raw) {
        byte[] content = new byte[raw.length + 1];
        content[0] = 0; // 0 unused bits in the final octet
        System.arraycopy(raw, 0, content, 1, raw.length);
        return derTag(0x03, content);
    }

    private static byte[] derOid(String oid) throws Exception {
        String[] parts = oid.split("\\.");
        ByteArrayOutputStream body = new ByteArrayOutputStream();
        int first  = Integer.parseInt(parts[0]);
        int second = Integer.parseInt(parts[1]);
        body.write(40 * first + second);
        for (int i = 2; i < parts.length; i++) {
            byte[] chunk = base128(Long.parseLong(parts[i]));
            body.write(chunk, 0, chunk.length);
        }
        return derTag(0x06, body.toByteArray());
    }

    private static byte[] base128(long val) {
        if (val == 0) return new byte[]{0};
        ArrayList<Byte> groups = new ArrayList<Byte>();
        while (val > 0) {
            groups.add(0, (byte) (val & 0x7F));
            val >>= 7;
        }
        byte[] out = new byte[groups.size()];
        for (int i = 0; i < out.length; i++) {
            out[i] = groups.get(i);
            if (i < out.length - 1) out[i] |= (byte) 0x80; // continuation bit on all but the last byte
        }
        return out;
    }

    private static byte[] derUtcTime(Date d) throws Exception {
        SimpleDateFormat fmt = new SimpleDateFormat("yyMMddHHmmss'Z'", Locale.US);
        fmt.setTimeZone(TimeZone.getTimeZone("UTC"));
        return derTag(0x17, fmt.format(d).getBytes("US-ASCII"));
    }
}
