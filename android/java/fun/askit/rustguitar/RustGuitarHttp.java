package fun.askit.rustguitar;

import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Streaming HTTPS GET over Android's HttpURLConnection (system TLS, certificates, proxy)
 * for rg-services::http::stream (SoundFont downloads, updater, support wall).
 */
public final class RustGuitarHttp {
    private static final int MAX_REDIRECTS = 10;
    private static final int CHUNK = 32 * 1024;

    /** Called synchronously on the calling worker thread; non-null return aborts with that error. */
    static native String nativeHead(long token, int status, long contentLength);
    static native String nativeChunk(long token, byte[] data, int len);

    public static final class StreamResult {
        public int status;
        public String error;
    }

    private RustGuitarHttp() {}

    public static StreamResult stream(String url, String[] headers, int connectMs, int readMs, long token) {
        StreamResult res = new StreamResult();
        HttpURLConnection conn = null;
        try {
            conn = openWithRedirects(url, headers, connectMs, readMs);
            int status = conn.getResponseCode();
            res.status = status;
            long len = conn.getContentLengthLong();
            if (len < 0) len = 0;

            String headErr = nativeHead(token, status, len);
            if (headErr != null) {
                res.error = headErr;
                return res;
            }

            InputStream in = status >= 400 ? conn.getErrorStream() : conn.getInputStream();
            if (in != null) {
                try (InputStream s = in) {
                    byte[] buf = new byte[CHUNK];
                    int n;
                    while ((n = s.read(buf)) > 0) {
                        String chunkErr = nativeChunk(token, buf, n);
                        if (chunkErr != null) {
                            res.error = chunkErr;
                            return res;
                        }
                    }
                }
            }
        } catch (Exception e) {
            String msg = e.getMessage();
            res.error = e.getClass().getSimpleName() + (msg != null ? ": " + msg : "");
        } finally {
            if (conn != null) conn.disconnect();
        }
        return res;
    }

    private static HttpURLConnection openWithRedirects(String url, String[] headers, int connectMs, int readMs)
            throws IOException {
        URL u = new URL(url);
        for (int hop = 0; ; hop++) {
            String proto = u.getProtocol();
            if (!"https".equals(proto) && !"http".equals(proto)) {
                throw new IOException("unsupported URL protocol: " + proto);
            }
            HttpURLConnection c = (HttpURLConnection) u.openConnection();
            c.setInstanceFollowRedirects(false);
            c.setConnectTimeout(connectMs);
            c.setReadTimeout(readMs);
            c.setRequestMethod("GET");
            if (headers != null) {
                for (int i = 0; i + 1 < headers.length; i += 2) {
                    c.setRequestProperty(headers[i], headers[i + 1]);
                }
            }
            int code = c.getResponseCode();
            boolean isRedirect = code == 301 || code == 302 || code == 303 || code == 307 || code == 308;
            String loc = isRedirect ? c.getHeaderField("Location") : null;
            if (loc == null) {
                return c;
            }
            c.disconnect();
            if (hop >= MAX_REDIRECTS) throw new IOException("too many redirects");
            URL next = new URL(u, loc);
            if ("https".equals(proto) && !"https".equals(next.getProtocol())) {
                throw new IOException("refused redirect from https to " + next.getProtocol());
            }
            u = next;
        }
    }
}
