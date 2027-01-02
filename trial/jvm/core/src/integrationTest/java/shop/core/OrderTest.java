package shop.core;

import static org.junit.jupiter.api.Assertions.*;

import org.junit.jupiter.api.Test;

class OrderTest {
    @Test
    void orders() {
        assertEquals(5, Cart.total(5));
    }
}
