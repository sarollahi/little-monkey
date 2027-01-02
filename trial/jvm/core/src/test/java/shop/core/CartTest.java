package shop.core;

import static org.junit.jupiter.api.Assertions.*;

import java.util.stream.Stream;
import org.junit.jupiter.api.*;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;

class CartTest {
    @Test
    void adds() {
        assertEquals(3, Cart.total(1, 2));
    }

    @Test
    void failsOnTheWrongTotal() {
        assertEquals(4, Cart.total(1, 2)); // FAILS HERE
    }

    @Test
    @DisplayName("pays \"at once\" (1/2)")
    void pays() {}

    @Test
    @Disabled("later")
    void isSkipped() {}

    @ParameterizedTest
    @ValueSource(ints = {1, 2})
    void takes(int price) {
        assertEquals(price, Cart.total(price));
    }

    @RepeatedTest(2)
    void again() {}

    @Test
    void failsInsideOfTheCart() {
        Cart.first(); // FAILS HERE
    }

    @Nested
    class Discounts {
        @Test
        void halves() {}

        @Test
        void failsTwice() {
            assertAll(() -> assertEquals(1, 2), () -> assertTrue(false)); // FAILS HERE
        }

        @Nested
        class Deeper {
            @Test
            void isFound() {}
        }
    }
}
