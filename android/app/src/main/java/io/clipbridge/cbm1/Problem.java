package io.clipbridge.cbm1;

final class Problem extends Exception {
    final String message;

    Problem(String message) {
        // Keep credentials, packets, origins and exception causes out of UI and logs.
        super(null, null, false, false);
        this.message = message;
    }

    static void require(boolean ok) throws Problem {
        if (!ok) throw new Problem("协议校验失败，操作已停止。");
    }
}
