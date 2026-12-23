package io.clipbridge.cbm1;

import java.net.URI;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.regex.Matcher;

final class Protocol {
    interface Clock {
        long seconds();
        long elapsedMillis();
    }

    interface Spake {
        Proof respond(String offer, String code) throws Problem;
    }

    static final class Proof implements AutoCloseable {
        final String packet;
        final byte[] key;
        final byte[] expected;

        Proof(String packet, String key, String expected) throws Problem {
            Problem.require(Wire.PROOF.matcher(packet).matches() && key.matches("[a-f0-9]{32}")
                    && Wire.KEY.matcher(expected).matches());
            this.packet = packet;
            this.key = Wire.unhex(key);
            this.expected = Wire.unhex(expected);
        }

        @Override
        public void close() {
            Arrays.fill(key, (byte) 0);
            Arrays.fill(expected, (byte) 0);
        }
    }

    interface Save {
        void verified(Wire.Pairing pair) throws Problem;
    }

    interface Clipboard {
        Snapshot read() throws Problem;
        void unchanged(Snapshot original) throws Problem;
        void replace(Snapshot original, String text) throws Problem;
    }

    record Snapshot(String text, long timestamp, String label, boolean sensitive) {}
    record HistoryItem(String entry, long time, String preview) {}

    static void pair(URI origin, String code, Relay.Endpoint endpoint, Spake spake, Save save,
            Clock clock, Relay.Guard guard) throws Problem {
        Problem.require(Wire.CODE.matcher(code).matches());
        Timing timing = new Timing(clock, Wire.PAIR_SECONDS);
        Wire.Pairing pair = null;
        boolean acceptAttempted = false;
        try {
            String offer = endpoint.post(Relay.Route.DIGITS, null, "CBP1.hello");
            Matcher m = Wire.OFFER.matcher(offer);
            Problem.require(m.matches() && !Wire.zero(m.group(1)));
            String id = m.group(1);
            guard.check();
            try (Proof proof = spake.respond(offer, code)) {
                Problem.require(proof.packet.startsWith("CBP1." + id + ".proof."));
                timing.check();
                guard.check();
                String sealed = endpoint.post(Relay.Route.DIGITS, null, proof.packet);
                pair = Wire.unseal(origin, id, sealed, proof.key, proof.expected, timing.check());
            }
            byte[] a = Wire.random(16);
            long now = timing.check();
            Wire.fresh(now, pair.issued, Wire.PAIR_SECONDS);
            guard.check();
            String response = endpoint.post(Relay.Route.PAIR, pair.access, Wire.seal(pair, "join", a, now));
            now = timing.check();
            Wire.fresh(now, pair.issued, Wire.PAIR_SECONDS);
            byte[] prove = Wire.open(pair, response, "prove", now, Wire.PAIR_SECONDS, timing.started, 32);
            Problem.require(prove.length == 32);
            Wire.prefix(prove, a);
            byte[] c = Wire.random(16);
            byte[] b = Arrays.copyOfRange(prove, 16, 32);
            Problem.require(!Wire.zero(Wire.hex(b)));
            guard.check();
            String accept = Wire.seal(pair, "accept", Wire.join(b, c), now);
            acceptAttempted = true;
            String receipt = endpoint.post(Relay.Route.PAIR, pair.access, accept);
            now = timing.check();
            Wire.fresh(now, pair.issued, Wire.PAIR_SECONDS);
            byte[] paired = Wire.open(pair, receipt, "paired", now, Wire.PAIR_SECONDS, timing.started, 16);
            Problem.require(paired.length == 16);
            Wire.prefix(paired, c);
            guard.check();
            save.verified(pair);
        } catch (Problem e) {
            if (!acceptAttempted) throw e;
            throw new Problem(e.message + " 未能确认手机已保存配对。请在电脑上仅撤销新增槽后重配。");
        } finally {
            if (pair != null) pair.clear();
        }
    }

    static void exchange(Wire.Pairing pair, Relay.Endpoint endpoint, Clipboard clipboard,
            Clock clock, Relay.Guard guard) throws Problem {
        Timing timing = new Timing(clock, Wire.TEXT_SECONDS);
        guard.check();
        Snapshot original = clipboard.read();
        if (original.sensitive()) throw new Problem("剪贴板标记为敏感，已停止交换。");
        byte[] source = Wire.source(pair, original.text());
        byte[] a = Wire.random(16);
        byte[] payload = Wire.join(a, source);
        String first;
        try {
            first = Wire.seal(pair, "text", payload, timing.check());
        } finally {
            Arrays.fill(source, (byte) 0);
            Arrays.fill(payload, (byte) 0);
        }
        guard.check();
        String response = endpoint.post(Relay.Route.TEXT, pair.access, first);
        byte[] value = Wire.open(pair, response, "value", timing.check(), Wire.TEXT_SECONDS,
                timing.started, Wire.TEXT_LIMIT + 32);
        String text;
        byte[] b;
        try {
            Problem.require(value.length > 32);
            Wire.prefix(value, a);
            b = Arrays.copyOfRange(value, 16, 32);
            Problem.require(!Wire.zero(Wire.hex(b)));
            byte[] encoded = Arrays.copyOfRange(value, 32, value.length);
            try {
                text = Wire.text(pair, encoded);
            } finally {
                Arrays.fill(encoded, (byte) 0);
            }
        } finally {
            Arrays.fill(value, (byte) 0);
        }
        byte[] c = Wire.random(16);
        guard.check();
        clipboard.unchanged(original);
        String apply = Wire.seal(pair, "apply", Wire.join(b, c), timing.check());
        guard.check();
        try {
            String receipt = endpoint.post(Relay.Route.TEXT, pair.access, apply);
            byte[] written = Wire.open(pair, receipt, "written", timing.check(), Wire.TEXT_SECONDS, timing.started, 16);
            Problem.require(written.length == 16);
            Wire.prefix(written, c);
            guard.check();
            clipboard.replace(original, text);
        } catch (Problem e) {
            throw new Problem(e.message + " 电脑可能已写入。请检查两端剪贴板。");
        }
    }

    static List<HistoryItem> list(Wire.Pairing pair, Relay.Endpoint endpoint, Clock clock,
            Relay.Guard guard) throws Problem {
        guard.check();
        String list = endpoint.post(Relay.Route.HISTORY_LIST, pair.access, "list");
        Problem.require(list.length() <= 9_100);
        String[] lines = list.split("\n", -1);
        Problem.require(lines[0].equals("CBHL1") && lines.length <= 21);
        long now = clock.seconds();
        ArrayList<HistoryItem> items = new ArrayList<>();
        Set<String> entries = new HashSet<>();
        long previous = Long.MAX_VALUE;
        byte[] key = Wire.historyKey(pair, "preview");
        try {
            for (int i = 1; i < lines.length; i++) {
                guard.check();
                String[] p = historyParts(lines[i], "preview", now);
                long stamped = Wire.timestamp(p[2]);
                Problem.require(entries.add(p[1]) && stamped <= previous);
                previous = stamped;
                byte[] bytes = Wire.decrypt(p, key, 256);
                try {
                    String preview = Wire.text(pair, bytes);
                    Problem.require((preview.startsWith("电脑 ") || preview.startsWith("手机 "))
                            && preview.codePoints().noneMatch(c -> c < 0x20 || (c >= 0x7f && c <= 0x9f)
                                || (c >= 0x2028 && c <= 0x202e) || (c >= 0x2066 && c <= 0x2069)));
                    items.add(new HistoryItem(p[1], stamped, preview));
                } finally {
                    Arrays.fill(bytes, (byte) 0);
                }
            }
        } finally {
            Arrays.fill(key, (byte) 0);
        }
        return items;
    }

    static String body(Wire.Pairing pair, Relay.Endpoint endpoint, HistoryItem item, Clock clock,
            Relay.Guard guard) throws Problem {
        Wire.fresh(clock.seconds(), item.time(), Wire.HISTORY_SECONDS);
        guard.check();
        String packet = endpoint.post(Relay.Route.HISTORY_GET, pair.access, item.entry());
        String[] p = historyParts(packet, "body", clock.seconds());
        Problem.require(item.entry().equals(p[1]) && item.time() == Wire.timestamp(p[2]));
        byte[] key = Wire.historyKey(pair, "body");
        try {
            byte[] bytes = Wire.decrypt(p, key, Wire.TEXT_LIMIT);
            try {
                return Wire.text(pair, bytes);
            } finally {
                Arrays.fill(bytes, (byte) 0);
            }
        } finally {
            Arrays.fill(key, (byte) 0);
        }
    }

    private static String[] historyParts(String packet, String kind, long now) throws Problem {
        String[] p = Wire.parts(packet);
        Problem.require(p[0].equals("CBH1") && p[3].equals(kind)
                && Wire.ID.matcher(p[1]).matches() && !Wire.zero(p[1]));
        Wire.fresh(now, Wire.timestamp(p[2]), Wire.HISTORY_SECONDS);
        return p;
    }

    private static final class Timing {
        private final Clock clock;
        private final long started;
        private final long monotonic;
        private final long ttl;
        private long last;

        Timing(Clock clock, long ttl) {
            this.clock = clock;
            this.started = clock.seconds();
            this.last = started;
            this.monotonic = clock.elapsedMillis();
            this.ttl = ttl;
        }

        long check() throws Problem {
            long now = clock.seconds();
            long elapsed = clock.elapsedMillis() - monotonic;
            if (now < last || now - started >= ttl || elapsed < 0 || elapsed >= ttl * 1000) {
                throw new Problem("操作已过期或设备时钟发生回退。");
            }
            last = now;
            return now;
        }
    }
}
