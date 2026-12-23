package io.clipbridge.cbm1;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.Proxy;
import java.net.URI;
import java.net.URISyntaxException;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Pattern;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLException;

final class Relay {
    enum Route {
        DIGITS("digits", 700),
        PAIR("pair", 512),
        TEXT("text", 350_000),
        HISTORY_LIST("history/list", 9_100),
        HISTORY_GET("history/get", 350_000);

        private final String path;
        private final int max;

        Route(String suffix, int max) {
            path = "/lab/cbm1/" + suffix;
            this.max = max;
        }
    }

    interface Guard {
        void check() throws Problem;
    }

    interface Endpoint {
        String post(Route route, String access, String packet) throws Problem;
    }

    private static final Pattern PACKET = Pattern.compile("[a-zA-Z0-9./+=]+");
    private static final Pattern RESPONSE_TYPE =
            Pattern.compile("text/plain(?:;[ \t]*charset=utf-8)?", Pattern.CASE_INSENSITIVE);
    private static final int TIMEOUT_MS = 9_000;
    private static final long RESPONSE_NS = 12_000_000_000L;

    static URI origin(String input) throws Problem {
        try {
            if (input.length() > 512) throw new URISyntaxException("", "");
            URI uri = new URI(input);
            String host = uri.getHost();
            int port = uri.getPort();
            String path = uri.getRawPath();
            if ("https".equalsIgnoreCase(uri.getScheme()) && host != null
                    && uri.getRawUserInfo() == null && uri.getRawQuery() == null
                    && uri.getRawFragment() == null && (path.isEmpty() || path.equals("/"))
                    && (port == -1 || (port > 0 && port <= 65535))) {
                String authority = host + (port == -1 ? "" : ":" + port);
                if (authority.equals(uri.getRawAuthority())) {
                    return URI.create("https://" + authority.toLowerCase(Locale.ROOT));
                }
            }
        } catch (URISyntaxException ignored) {
            // Give one fixed message without repeating user input.
        }
        throw new Problem("请输入 HTTPS origin，只包含域名和可选端口。");
    }

    static Endpoint connect(URI origin, Guard guard) {
        return (route, access, packet) -> post(origin, guard, route, access, packet);
    }

    static URL url(URI origin, Route route) throws Problem {
        try {
            // The origin is validated again here. No packet or response controls the path.
            return Relay.origin(origin.toASCIIString()).resolve(route.path).toURL();
        } catch (IOException e) {
            throw new Problem("HTTPS origin 无效。");
        }
    }

    static byte[] request(Route route, String access, String packet) throws Problem {
        Problem.require(route == Route.DIGITS ? access == null : access != null && Wire.KEY.matcher(access).matches());
        Problem.require(packet.length() <= 350_000 && PACKET.matcher(packet).matches());
        Problem.require(switch (route) {
            case DIGITS -> packet.equals("CBP1.hello") || Wire.PROOF.matcher(packet).matches();
            case PAIR -> packet.startsWith("CBX1.") && packet.length() <= 512;
            case TEXT -> packet.startsWith("CBX1.");
            case HISTORY_LIST -> packet.equals("list");
            case HISTORY_GET -> Wire.ID.matcher(packet).matches();
        });
        return ("{\"packet\":\"" + packet + "\"}").getBytes(StandardCharsets.US_ASCII);
    }

    private static String post(URI origin, Guard guard, Route route, String access, String packet)
            throws Problem {
        byte[] data = request(route, access, packet);
        HttpsURLConnection conn = null;
        try {
            guard.check();
            conn = (HttpsURLConnection) url(origin, route).openConnection(Proxy.NO_PROXY);
            conn.setRequestMethod("POST");
            conn.setInstanceFollowRedirects(false);
            conn.setUseCaches(false);
            conn.setConnectTimeout(TIMEOUT_MS);
            conn.setReadTimeout(TIMEOUT_MS);
            conn.setFixedLengthStreamingMode(data.length);
            conn.setDoOutput(true);
            conn.setRequestProperty("Content-Type", "application/json");
            conn.setRequestProperty("Accept", "text/plain");
            conn.setRequestProperty("Accept-Encoding", "identity");
            conn.setRequestProperty("Cache-Control", "no-store");
            if (access != null) conn.setRequestProperty("Authorization", "Bearer " + access);
            guard.check();
            long start = System.nanoTime();
            try (OutputStream output = conn.getOutputStream()) {
                guard.check();
                output.write(data);
            }
            guard.check();
            int status = conn.getResponseCode();
            guard.check();
            checkStatus(status);
            Problem.require(RESPONSE_TYPE.matcher(singleHeader(conn, "Content-Type")).matches());
            String encoding = singleHeader(conn, "Content-Encoding");
            Problem.require(encoding.isEmpty() || encoding.equalsIgnoreCase("identity"));
            long length = conn.getContentLengthLong();
            Problem.require(length <= route.max);
            try (InputStream input = conn.getInputStream()) {
                return read(input, route.max, start, guard, length);
            }
        } catch (SSLException e) {
            throw new Problem("TLS 连接或证书校验失败。");
        } catch (IOException e) {
            throw new Problem("HTTPS 请求中断或超时。请检查两端状态。");
        } finally {
            if (conn != null) conn.disconnect();
        }
    }

    private static String singleHeader(HttpsURLConnection conn, String name) throws Problem {
        String value = null;
        for (Map.Entry<String, List<String>> row : conn.getHeaderFields().entrySet()) {
            if (name.equalsIgnoreCase(row.getKey())) {
                Problem.require(value == null && row.getValue().size() == 1);
                value = row.getValue().get(0);
            }
        }
        return value == null ? "" : value;
    }

    static String read(InputStream input, int max, long start, Guard guard, long length)
            throws IOException, Problem {
        ByteArrayOutputStream result = new ByteArrayOutputStream();
        byte[] buf = new byte[4096];
        while (true) {
            guard.check();
            Problem.require(System.nanoTime() - start < RESPONSE_NS);
            int count = input.read(buf, 0, Math.min(buf.length, max - result.size() + 1));
            if (count < 0) break;
            Problem.require(count <= max - result.size());
            for (int i = 0; i < count; i++) {
                int c = buf[i];
                Problem.require(c == '\n' || (c >= 0x20 && c <= 0x7e));
            }
            result.write(buf, 0, count);
        }
        guard.check();
        Problem.require(System.nanoTime() - start < RESPONSE_NS
                && (length < 0 || length == result.size()));
        return new String(result.toByteArray(), StandardCharsets.US_ASCII);
    }

    static void checkStatus(int code) throws Problem {
        if (code == 200) return;
        throw new Problem(switch (code) {
            case 301, 302, 303, 307, 308 -> "中转返回了重定向，已拒绝。";
            case 401 -> "中转拒绝了本机凭据。";
            case 403 -> "配对窗口未开放或已关闭。";
            case 404, 405, 501 -> "中转未提供所需的 CBM1 接口。";
            case 409 -> "中转或电脑正忙，或本次请求有冲突。";
            case 410 -> "这条配对已退役。";
            case 422 -> "对端拒绝了本次请求。";
            case 429 -> "请求过于频繁，请稍后手动操作。";
            case 503 -> "中转暂不可用。";
            case 504 -> "等待电脑回复超时。";
            default -> "中转拒绝了请求。";
        });
    }
}
