package shop.core;

import static org.junit.jupiter.api.Assertions.*;

import java.util.stream.Stream;
import org.junit.jupiter.api.*;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;

class ValuesTest {
    @ParameterizedTest(name = "{0} is a word")
    @ValueSource(strings = {"one", "two"})
    void namesItsOwn(String word) {
        assertNotNull(word);
    }

    @ParameterizedTest
    @ValueSource(ints = {1, 2})
    void failsForSome(int value) {
        assertTrue(value < 2, "too much"); // FAILS HERE
    }

    @ParameterizedTest
    @ValueSource(ints = {1, 2})
    void failsForOthers(int value) {
        assertTrue(value > 1, "too little"); // FAILS HERE
    }

    @TestFactory
    Stream<DynamicTest> made() {
        return Stream.of("a", "b").map(name -> DynamicTest.dynamicTest("made " + name, () -> {}));
    }
}
