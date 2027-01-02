package shop.core;

import org.junit.jupiter.api.*;

class HookTest {
    @BeforeAll
    static void open() {
        throw new IllegalStateException("no table"); // FAILS HERE
    }

    @Test
    void isUnreached() {}
}
