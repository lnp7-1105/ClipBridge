package io.clipbridge.cbm1;

import java.net.URI;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Base64;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import javax.crypto.Cipher;
import javax.crypto.Mac;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

final class Wire {
    static final int TEXT_LIMIT = 262_144;
    static final long PAIR_SECONDS = 90;
    static final long TEXT_SECONDS = 300;
    static final long HISTORY_SECONDS = 30 * 86_400;
    static final Pattern ID = Pattern.compile("[0-9a-f]{32}");
    static final Pattern KEY = Pattern.compile("[0-9a-f]{64}");
    static final Pattern CODE = Pattern.compile("[0-9]{6}");
    static final Pattern OFFER = Pattern.compile("CBP1\\.([0-9a-f]{32})\\.offer\\.04[0-9a-f]{128}");
    static final Pattern PROOF = Pattern.compile("CBP1\\.([0-9a-f]{32})\\.proof\\.04[0-9a-f]{192}");
    private static final Pattern SEALED = Pattern.compile(
            "(CBP1\\.([0-9a-f]{32})\\.sealed\\.([0-9a-f]{64})([0-9a-f]{24}))([0-9a-f]{516})");
    private static final Pattern TIME = Pattern.compile("[0-9]{10}");
    private static final Pattern NONCE = Pattern.compile("[0-9a-f]{24}");
    private static final String HEX = "0123456789abcdef";
    private static final SecureRandom RNG = new SecureRandom();

    static final class Pairing {
        final URI origin;
        final String id;
        final long issued;
        final byte[] tx;
        final byte[] rx;
        final String access;

        private Pairing(URI origin, String id, long issued, byte[] tx, byte[] rx, String access) {
            this.origin = origin;
            this.id = id;
            this.issued = issued;
            this.tx = tx;
            this.rx = rx;
            this.access = access;
        }

        static Pairing parse(URI origin, String raw, boolean invite) throws Problem {
            String[] fields = raw.split("\\.", -1);
            Problem.require(raw.length() == 242 && fields.length == 6
                    && fields[0].equals(invite ? "CBX" : "CBK")
                    && ID.matcher(fields[1]).matches() && !zero(fields[1])
                    && TIME.matcher(fields[2]).matches());
            for (int i = 3; i < 6; i++) {
                Problem.require(KEY.matcher(fields[i]).matches() && !zero(fields[i]));
            }
            Problem.require(!fields[3].equals(fields[4]) && !fields[3].equals(fields[5])
                    && !fields[4].equals(fields[5]));
            return new Pairing(origin, fields[1], Long.parseLong(fields[2]),
                    unhex(fields[3]), unhex(fields[4]), fields[5]);
        }

        String localRecord() {
            return "CBK." + id + "." + issued + "." + hex(tx) + "." + hex(rx) + "." + access;
        }

        void clear() {
            Arrays.fill(tx, (byte) 0);
            Arrays.fill(rx, (byte) 0);
        }
    }

    static Pairing unseal(URI origin, String id, String packet, byte[] key, byte[] expected,
            long now) throws Problem {
        Matcher m = SEALED.matcher(packet);
        Problem.require(m.matches() && id.equals(m.group(2)) && !zero(m.group(4))
                && MessageDigest.isEqual(expected, unhex(m.group(3))));
        byte[] invite = gcm(false, key, unhex(m.group(4)), ascii(m.group(1)), unhex(m.group(5)));
        Pairing pair = null;
        try {
            pair = Pairing.parse(origin, utf8(invite), true);
            Problem.require(id.equals(pair.id));
            fresh(now, pair.issued, PAIR_SECONDS);
            return pair;
        } catch (Problem e) {
            if (pair != null) pair.clear();
            throw e;
        } finally {
            Arrays.fill(invite, (byte) 0);
        }
    }

    static String seal(Pairing pair, String kind, byte[] payload, long now) throws Problem {
        byte[] nonce = random(12);
        String head = "CBX1." + pair.id + "." + kind + "." + now + "." + hex(nonce);
        Problem.require(TIME.matcher(Long.toString(now)).matches());
        return head + "." + Base64.getEncoder().encodeToString(
                gcm(true, pair.tx, nonce, ascii(head), payload));
    }

    static byte[] open(Pairing pair, String packet, String kind, long now, long ttl,
            long started, int max) throws Problem {
        String[] p = parts(packet);
        Problem.require(p[0].equals("CBX1") && pair.id.equals(p[1]) && kind.equals(p[2]));
        long sent = timestamp(p[3]);
        fresh(now, sent, ttl);
        Problem.require(sent >= started - 10);
        return decrypt(p, pair.rx, max);
    }

    static String[] parts(String packet) throws Problem {
        Problem.require(packet.length() <= 350_000);
        String[] p = packet.split("\\.", 7);
        Problem.require(p.length == 6);
        return p;
    }

    static long timestamp(String value) throws Problem {
        Problem.require(TIME.matcher(value).matches());
        return Long.parseLong(value);
    }

    static byte[] decrypt(String[] p, byte[] key, int max) throws Problem {
        Problem.require(NONCE.matcher(p[4]).matches() && !zero(p[4])
                && p[5].length() <= ((max + 18) / 3) * 4);
        byte[] sealed;
        try {
            sealed = Base64.getDecoder().decode(p[5]);
        } catch (IllegalArgumentException e) {
            throw new Problem("密文编码无效。");
        }
        Problem.require(sealed.length > 16 && sealed.length <= max + 16
                && Base64.getEncoder().encodeToString(sealed).equals(p[5]));
        return gcm(false, key, unhex(p[4]), ascii(String.join(".", Arrays.copyOf(p, 5))), sealed);
    }

    static void fresh(long now, long sent, long ttl) throws Problem {
        Problem.require(sent <= now + 10 && now < sent + ttl);
    }

    static void prefix(byte[] data, byte[] challenge) throws Problem {
        Problem.require(data.length >= challenge.length
                && MessageDigest.isEqual(challenge, Arrays.copyOf(data, challenge.length)));
    }

    static String text(Pairing pair, byte[] data) throws Problem {
        Problem.require(data.length > 0 && data.length <= TEXT_LIMIT);
        String text = utf8(data);
        String lower = text.toLowerCase(Locale.ROOT);
        if (text.indexOf(0) >= 0 || lower.contains("cbk.") || lower.contains("cbx.")
                || lower.contains("cbp1.")
                || lower.contains("bearer ") || lower.contains("#cb-connect=")
                || lower.contains(pair.access) || lower.contains(hex(pair.tx)) || lower.contains(hex(pair.rx))) {
            throw new Problem("文本包含隐私标记或配对材料，已拒绝。");
        }
        return text;
    }

    static byte[] source(Pairing pair, String text) throws Problem {
        Problem.require(text.length() <= TEXT_LIMIT);
        byte[] data;
        try {
            ByteBuffer b = StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap(text));
            data = new byte[b.remaining()];
            b.get(data);
        } catch (CharacterCodingException e) {
            throw new Problem("剪贴板文本不是有效 UTF-8。");
        }
        text(pair, data);
        return data;
    }

    static String utf8(byte[] data) throws Problem {
        try {
            return StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(data)).toString();
        } catch (CharacterCodingException e) {
            throw new Problem("收到无效 UTF-8 文本。");
        }
    }

    static byte[] historyKey(Pairing pair, String kind) throws Problem {
        byte[] prk = null;
        try {
            Mac mac = Mac.getInstance("HmacSHA256");
            mac.init(new SecretKeySpec(unhex(pair.id), "HmacSHA256"));
            prk = mac.doFinal(pair.rx);
            mac.init(new SecretKeySpec(prk, "HmacSHA256"));
            mac.update(ascii("CBH1/" + kind));
            return mac.doFinal(new byte[]{1});
        } catch (GeneralSecurityException e) {
            throw new Problem("历史密钥不可用。");
        } finally {
            if (prk != null) Arrays.fill(prk, (byte) 0);
        }
    }

    static byte[] gcm(boolean seal, byte[] key, byte[] nonce, byte[] aad, byte[] data)
            throws Problem {
        try {
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(seal ? Cipher.ENCRYPT_MODE : Cipher.DECRYPT_MODE,
                    new SecretKeySpec(key, "AES"), new GCMParameterSpec(128, nonce));
            cipher.updateAAD(aad);
            return cipher.doFinal(data);
        } catch (GeneralSecurityException e) {
            throw new Problem("密文认证失败，操作已停止。");
        }
    }

    static byte[] random(int length) throws Problem {
        byte[] b = new byte[length];
        RNG.nextBytes(b);
        int set = 0;
        for (byte value : b) set |= value;
        Problem.require(set != 0);
        return b;
    }

    static byte[] join(byte[] a, byte[] b) {
        byte[] out = Arrays.copyOf(a, a.length + b.length);
        System.arraycopy(b, 0, out, a.length, b.length);
        return out;
    }

    static byte[] ascii(String s) {
        return s.getBytes(StandardCharsets.US_ASCII);
    }

    static String hex(byte[] bytes) {
        char[] out = new char[bytes.length * 2];
        for (int i = 0; i < bytes.length; i++) {
            out[2 * i] = HEX.charAt((bytes[i] & 255) >>> 4);
            out[2 * i + 1] = HEX.charAt(bytes[i] & 15);
        }
        return new String(out);
    }

    static byte[] unhex(String s) {
        byte[] bytes = new byte[s.length() / 2];
        for (int i = 0; i < bytes.length; i++) {
            bytes[i] = (byte) (HEX.indexOf(s.charAt(2 * i)) * 16 + HEX.indexOf(s.charAt(2 * i + 1)));
        }
        return bytes;
    }

    static boolean zero(String s) {
        return s.chars().allMatch(c -> c == '0');
    }
}
