package io.clipbridge.cbm1;

import static org.junit.Assert.*;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Base64;
import java.util.List;
import org.junit.Test;

public class ProtocolTest {
    private static final long T = 1798000000;
    private static final URI ORIGIN = URI.create("https://relay.example.invalid:18443");
    private static final String ID = "11".repeat(16);
    private static final String TX = "44".repeat(32);
    private static final String RX = "22".repeat(32);
    private static final String ACCESS = "55".repeat(32);
    private static final String ENTRY = "33".repeat(16);
    private static final String OFFER = "CBP1." + ID + ".offer.04" + "66".repeat(64);
    private static final String PROOF = "CBP1." + ID + ".proof.04" + "77".repeat(96);
    private static final String TEMP = "99".repeat(16);
    private static final String CONFIRM = "88".repeat(32);
    private static final String PREVIEW = "CBH1." + ENTRY + "." + T + ".preview." + "04".repeat(12)
            + ".GhG95tIIO1cwQmPrHTuz3TKJZrW4KMTbTixZn+kkpVuf76t3rCBl7A==";
    private static final String BODY = "CBH1." + ENTRY + "." + T + ".body." + "05".repeat(12)
            + ".RUAi7gTAeKiGlYUpRU6lJZCxZGgG4kk1hMa/9LW+21grXAaJUA==";
    private static final Relay.Guard ACTIVE = () -> {};

    private static final class Time implements Protocol.Clock {
        long now = T;
        long monotonic;
        @Override public long seconds() { return now; }
        @Override public long elapsedMillis() { return monotonic; }
    }

    private static final class Clip implements Protocol.Clipboard {
        Protocol.Snapshot current = snap("  synthetic phone 🌉\n\t ", 1, false);
        int writes;
        int checks;
        @Override public Protocol.Snapshot read() { return current; }
        @Override public void unchanged(Protocol.Snapshot original) throws Problem {
            checks++;
            Problem.require(original.equals(current));
        }
        @Override public void replace(Protocol.Snapshot original, String text) throws Problem {
            unchanged(original);
            current = snap(text, current.timestamp() + 1, true);
            writes++;
        }
    }

    private static Protocol.Snapshot snap(String text, long time, boolean sensitive) {
        return new Protocol.Snapshot(text, time, "fixture", sensitive);
    }

    private static String invite(String id, long issued) {
        return "CBX." + id + "." + issued + "." + TX + "." + RX + "." + ACCESS;
    }

    private static Wire.Pairing mobile() throws Problem {
        return Wire.Pairing.parse(ORIGIN, "CBK" + invite(ID, T).substring(3), false);
    }

    private static Wire.Pairing pc(String id) throws Problem {
        String raw = "CBK." + id + "." + T + "." + RX + "." + TX + "." + ACCESS;
        return Wire.Pairing.parse(ORIGIN, raw, false);
    }

    private static String sealed(String id, String confirmation, String invitation) throws Problem {
        String head = "CBP1." + id + ".sealed." + confirmation + "ab".repeat(12);
        return head + Wire.hex(Wire.gcm(true, Wire.unhex(TEMP), Wire.unhex("ab".repeat(12)),
                Wire.ascii(head), Wire.ascii(invitation)));
    }

    private static final class Enrollment implements Relay.Endpoint {
        int step;
        int saves;
        boolean badChallenge;
        String invitation = invite(ID, T);
        String confirmation = CONFIRM;
        final Time time;
        Enrollment(Time time) { this.time = time; }

        void run() throws Problem {
            Protocol.pair(ORIGIN, "012345", this, (offer, code) -> {
                assertTrue(OFFER.equals(offer));
                assertTrue("012345".equals(code));
                return new Protocol.Proof(PROOF, TEMP, CONFIRM);
            }, pair -> {
                assertTrue(pair.id.equals(ID) && pair.access.equals(ACCESS) && step == 4);
                saves++;
            }, time, ACTIVE);
        }

        @Override public String post(Relay.Route route, String access, String raw) throws Problem {
            if (step == 0 || step == 1) {
                assertTrue(route == Relay.Route.DIGITS && access == null);
                assertTrue((step == 0 ? "CBP1.hello" : PROOF).equals(raw));
                Relay.request(route, access, raw);
                return step++ == 0 ? OFFER : sealed(ID, confirmation, invitation);
            }
            assertTrue(route == Relay.Route.PAIR && ACCESS.equals(access));
            if (step++ == 2) {
                byte[] a = Wire.open(pc(ID), raw, "join", time.now, 90, T, 16);
                return Wire.seal(pc(ID), "prove", Wire.join(a, new byte[]{1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16}), T);
            }
            byte[] accept = Wire.open(pc(ID), raw, "accept", time.now, 90, T, 32);
            assertTrue(accept.length == 32 && accept[16 - 1] == 16);
            byte[] c = Arrays.copyOfRange(accept, 16, 32);
            if (badChallenge) c[0] ^= 1;
            return Wire.seal(pc(ID), "paired", c, T);
        }
    }

    @Test public void savesOnlyAfterValidFinalPairingReceipt() throws Problem {
        Enrollment correct = new Enrollment(new Time());
        correct.run();
        assertEquals(1, correct.saves);
        Enrollment bad = new Enrollment(new Time());
        bad.badChallenge = true;
        Problem error = assertThrows(Problem.class, bad::run);
        assertTrue(error.message.contains("仅撤销新增槽"));
        assertEquals(0, bad.saves);
    }

    @Test public void rejectsWrongPeerConfirmationExpiredAndForeignInviteBeforeAuthorization() {
        Enrollment wrongCode = new Enrollment(new Time());
        wrongCode.confirmation = "a1".repeat(32);
        assertThrows(Problem.class, wrongCode::run);
        assertEquals(2, wrongCode.step);
        Enrollment foreign = new Enrollment(new Time());
        foreign.invitation = invite("12".repeat(16), T);
        assertThrows(Problem.class, foreign::run);
        assertEquals(2, foreign.step);
        Enrollment expired = new Enrollment(new Time());
        expired.invitation = invite(ID, T - 90);
        assertThrows(Problem.class, expired::run);
        assertEquals(2, expired.step);
    }

    @Test public void pairRecordRejectsDuplicateZeroMissingAndWrongPrefix() {
        for (String invalid : List.of(invite(ID, T).replace(TX, RX), invite("00".repeat(16), T),
                invite(ID, T).replace(ACCESS, "00".repeat(32)), invite(ID, T).replace("." + ACCESS, ""),
                invite(ID, T).replace("CBX.", "CBK."))) {
            assertThrows(Problem.class, () -> Wire.Pairing.parse(ORIGIN, invalid, true));
        }
    }

    private static final class Windows implements Relay.Endpoint {
        final Clip clip;
        final Time clock;
        int requests;
        boolean raceBeforeCommit;
        boolean raceAfterCommit;
        boolean dropReceipt;
        boolean badReceipt;
        boolean foreignPair;
        boolean expired;
        boolean cancel;
        boolean changeType;
        String value = "  synthetic Windows 🌉\r\n\t ";
        Windows(Clip clip, Time clock) { this.clip = clip; this.clock = clock; }
        void run() throws Problem {
            Protocol.exchange(mobile(), this, clip, clock, () -> Problem.require(!cancel));
        }
        @Override public String post(Relay.Route route, String access, String raw) throws Problem {
            assertTrue(route == Relay.Route.TEXT && ACCESS.equals(access));
            Relay.request(route, access, raw);
            byte[] b = Wire.unhex("33".repeat(16));
            if (requests++ == 0) {
                byte[] text = Wire.open(pc(ID), raw, "text", clock.now, 300, T, Wire.TEXT_LIMIT + 16);
                assertTrue(clip.current.text().equals(Wire.utf8(Arrays.copyOfRange(text, 16, text.length))));
                if (raceBeforeCommit) clip.current = snap(clip.current.text(), 2, false);
                if (changeType) clip.current = snap(clip.current.text(), 1, true);
                if (expired) clock.monotonic = 300_000;
                return Wire.seal(pc(foreignPair ? "10".repeat(16) : ID), "value", Wire.join(
                        Wire.join(Arrays.copyOf(text, 16), b), value.getBytes(StandardCharsets.UTF_8)), T);
            }
            byte[] apply = Wire.open(pc(ID), raw, "apply", clock.now, 300, T, 32);
            Wire.prefix(apply, b);
            if (raceAfterCommit) clip.current = snap("changed", 2, false);
            if (dropReceipt) throw new Problem("模拟连接中断。");
            byte[] c = Arrays.copyOfRange(apply, 16, 32);
            if (badReceipt) c[0] ^= 1;
            return Wire.seal(pc(ID), "written", c, T);
        }
    }

    @Test public void exchangePreservesWhitespaceEmojiAndChecksClipboardTwice() throws Problem {
        Clip clip = new Clip();
        Windows pc = new Windows(clip, new Time());
        pc.run();
        assertEquals(2, clip.checks);
        assertEquals(1, clip.writes);
        assertTrue(pc.value.equals(clip.current.text()));
    }

    @Test public void anySnapshotChangeBeforeApplyStopsWithoutCommit() {
        for (boolean typeOnly : new boolean[]{false, true}) {
            Clip clip = new Clip();
            Windows pc = new Windows(clip, new Time());
            pc.raceBeforeCommit = !typeOnly;
            pc.changeType = typeOnly;
            assertThrows(Problem.class, pc::run);
            assertEquals(1, pc.requests);
            assertEquals(0, clip.writes);
        }
    }

    @Test public void changedClipboardOrLostOrWrongReceiptNeverWritesMobile() {
        for (int scenario = 0; scenario < 3; scenario++) {
            Clip clip = new Clip();
            Windows pc = new Windows(clip, new Time());
            pc.raceAfterCommit = scenario == 0;
            pc.dropReceipt = scenario == 1;
            pc.badReceipt = scenario == 2;
            Problem failure = assertThrows(Problem.class, pc::run);
            assertTrue(failure.message.contains("电脑可能已写入"));
            assertEquals(2, pc.requests);
            assertEquals(0, clip.writes);
        }
    }

    @Test public void wrongSlotExpiredExchangeAndCancellationDoNotCommit() {
        for (int scenario = 0; scenario < 3; scenario++) {
            Windows pc = new Windows(new Clip(), new Time());
            pc.foreignPair = scenario == 0;
            pc.expired = scenario == 1;
            pc.cancel = scenario == 2;
            assertThrows(Problem.class, pc::run);
            assertEquals(pc.cancel ? 0 : 1, pc.requests);
            assertEquals(0, pc.clip.writes);
        }
    }

    @Test public void sensitiveMalformedAndOverLimitTextsNeverLeaveMobile() {
        for (String s : List.of("", "bad\0", "bEaReR hidden", ACCESS, "#cb-connect=sample",
                "\ud800", "🌉".repeat(65_537))) {
            Clip clip = new Clip();
            clip.current = snap(s, 1, false);
            Windows pc = new Windows(clip, new Time());
            assertThrows(Problem.class, pc::run);
            assertEquals(0, pc.requests);
        }
        Clip clip = new Clip();
        clip.current = snap("normal", 1, true);
        Windows pc = new Windows(clip, new Time());
        assertThrows(Problem.class, pc::run);
        assertEquals(0, pc.requests);
    }

    @Test public void full256KiBInteroperates() throws Problem {
        Clip clip = new Clip();
        clip.current = snap("🌉".repeat(65_536), 1, false);
        Windows pc = new Windows(clip, new Time());
        pc.value = "x".repeat(262_144);
        pc.run();
        assertEquals(1, clip.writes);
        assertTrue(pc.value.equals(clip.current.text()));
    }

    private static Relay.Endpoint history(String list, String body) {
        return (route, access, raw) -> {
            assertTrue(ACCESS.equals(access));
            if (route == Relay.Route.HISTORY_LIST) {
                assertTrue("list".equals(raw));
                return list;
            }
            assertEquals(Relay.Route.HISTORY_GET, route);
            assertTrue(ENTRY.equals(raw));
            return body;
        };
    }

    @Test public void decryptsRepositoryHistoryVectorAndFetchesOnlySelectedBody() throws Problem {
        Relay.Endpoint endpoint = history("CBHL1\n" + PREVIEW, BODY);
        List<Protocol.HistoryItem> rows = Protocol.list(mobile(), endpoint, new Time(), ACTIVE);
        assertEquals(1, rows.size());
        assertTrue("电脑 合成测试 🌉".equals(rows.get(0).preview()));
        assertTrue("合成测试 🌉\r\n  ".equals(Protocol.body(mobile(), endpoint, rows.get(0), new Time(), ACTIVE)));
        assertTrue(Protocol.list(mobile(), history("CBHL1", ""), new Time(), ACTIVE).isEmpty());
    }

    @Test public void rejectsDuplicateOverLimitStaleFutureAndWrongHistoryEntry() throws Problem {
        for (String list : List.of("CBHL1\n" + PREVIEW + "\n" + PREVIEW, "CBHL1" + ("\n" + PREVIEW).repeat(21),
                "CBHL1\n", "CBHL1\n" + BODY, "CBHL1\n" + PREVIEW + "\n")) {
            assertThrows(Problem.class, () -> Protocol.list(mobile(), history(list, BODY), new Time(), ACTIVE));
        }
        Relay.Endpoint endpoint = history("CBHL1\n" + PREVIEW, BODY);
        Time time = new Time();
        time.now = T - 11;
        assertThrows(Problem.class, () -> Protocol.list(mobile(), endpoint, time, ACTIVE));
        time.now = T - 10;
        assertEquals(1, Protocol.list(mobile(), endpoint, time, ACTIVE).size());
        time.now = T + Wire.HISTORY_SECONDS - 1;
        assertEquals(1, Protocol.list(mobile(), endpoint, time, ACTIVE).size());
        time.now++;
        assertThrows(Problem.class, () -> Protocol.list(mobile(), endpoint, time, ACTIVE));
        Protocol.HistoryItem wrong = new Protocol.HistoryItem(ENTRY, T + 1, "synthetic");
        assertThrows(Problem.class, () -> Protocol.body(mobile(), endpoint, wrong, new Time(), ACTIVE));
        String foreign = BODY.replace(ENTRY, "66".repeat(16));
        Protocol.HistoryItem choice = new Protocol.HistoryItem(ENTRY, T, "synthetic");
        assertThrows(Problem.class, () -> Protocol.body(mobile(), history("", foreign), choice, new Time(), ACTIVE));
    }

    @Test public void rejectsSyntheticTamperingNonCanonicalBase64AndWrongDirection() throws Problem {
        Wire.Pairing record = mobile();
        String pkt = Wire.seal(pc(ID), "written", new byte[16], T);
        assertThrows(Problem.class, () -> Wire.open(record, pkt.replace("written", "paired"),
                "paired", T, 90, T, 16));
        assertThrows(Problem.class, () -> Wire.open(record, pkt.substring(0, pkt.length() - 1),
                "written", T, 300, T, 16));
        String wrong = Wire.seal(record, "written", new byte[16], T);
        assertThrows(Problem.class, () -> Wire.open(record, wrong, "written", T, 300, T, 16));
        String[] p = Wire.parts(pkt);
        assertEquals(32, Base64.getDecoder().decode(p[5]).length);
    }
}
