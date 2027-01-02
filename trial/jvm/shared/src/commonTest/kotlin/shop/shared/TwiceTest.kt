package shop.shared

import kotlin.test.Test
import kotlin.test.assertEquals

class TwiceTest {
    @Test
    fun doubles() = assertEquals(4, twice(2))

    @Test
    fun failsOnEveryPlatform() {
        assertEquals(5, twice(2)) // FAILS HERE
    }
}
