package io.clipbridge.cbm1;

import static org.junit.Assert.*;
import java.io.ByteArrayInputStream;
import java.net.URI;
import java.util.List;
import org.junit.Test;

public class RelayTest {
    @Test public void validatesOriginBeforeAnyRequestAndBuildsOnlyNewRoutes() throws Exception {
        URI origin = Relay.origin("https://RELAY.example.invalid:18443/");
        assertTrue("https://relay.example.invalid:18443".equals(origin.toString()));
        String[] path = {"digits", "pair", "text", "history/list", "history/get"};
        Relay.Route[] routes = Relay.Route.values();
        assertEquals(path.length, routes.length);
        for (int i = 0; i < routes.length; i++) {
            assertTrue(Relay.url(origin, routes[i]).toString().equals(origin + "/lab/cbm1/" + path[i]));
        }
        for (String candidate : List.of("http://relay.example.invalid", "//relay.example.invalid",
                "https://relay.example.invalid/lab/cbx1", "https://relay.example.invalid/%2f",
                "https://u@relay.example.invalid", "https://relay.example.invalid?",
                "https://relay.example.invalid/#", "https://relay.example.invalid:",
                "https://relay.example.invalid:0", "https://relay.example.invalid:65536",
                "https://relay.example.invalid\\@else.example.invalid")) {
            assertThrows(Problem.class, () -> Relay.origin(candidate));
        }
        assertThrows(Problem.class, () -> Relay.url(URI.create("http://relay.example.invalid"), routes[0]));
    }

    @Test public void digitsRequestsCarryOnlyPublicPacketsAndNoCredential() throws Problem {
        byte[] json = Relay.request(Relay.Route.DIGITS, null, "CBP1.hello");
        assertTrue(java.util.Arrays.equals(Wire.ascii("{\"packet\":\"CBP1.hello\"}"), json));
        String fixture = "aa".repeat(32);
        String proof = "CBP1." + "11".repeat(16) + ".proof.04" + "66".repeat(96);
        Relay.request(Relay.Route.DIGITS, null, proof);
        assertThrows(Problem.class, () -> Relay.request(Relay.Route.DIGITS, null, proof + "." + fixture));
        assertThrows(Problem.class, () -> Relay.request(Relay.Route.DIGITS, fixture, proof));
        assertThrows(Problem.class, () -> Relay.request(Relay.Route.DIGITS, null, "012345"));
        assertThrows(Problem.class, () -> Relay.request(Relay.Route.PAIR, null, "CBX1.invalid"));
        assertThrows(Problem.class, () -> Relay.request(Relay.Route.HISTORY_GET, fixture, "list"));
        assertThrows(Problem.class, () -> Relay.request(Relay.Route.HISTORY_LIST, fixture, "list\"}"));
    }

    @Test public void onlyStatus200SucceedsAndErrorsNeverCarryResponseData() throws Problem {
        Relay.checkStatus(200);
        for (int status : new int[]{204, 301, 302, 303, 307, 308, 400, 401, 403, 404,
                409, 410, 422, 429, 500, 503, 504}) {
            assertThrows(Problem.class, () -> Relay.checkStatus(status));
        }
    }

    @Test public void boundsResponseAndRejectsInvalidAsciiAndTruncatedBody() throws Exception {
        for (byte[] data : new byte[][]{Wire.ascii("too long"), {0}, {(byte) 0xff}, {13}}) {
            assertThrows(Problem.class, () -> Relay.read(new ByteArrayInputStream(data), 5,
                    System.nanoTime(), () -> {}, -1));
        }
        assertThrows(Problem.class, () -> Relay.read(new ByteArrayInputStream(Wire.ascii("short")), 5,
                System.nanoTime(), () -> {}, 6));
        assertTrue("test\n".equals(Relay.read(new ByteArrayInputStream(Wire.ascii("test\n")), 5,
                System.nanoTime(), () -> {}, 5)));
    }
}
