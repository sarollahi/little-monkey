package shop.app

import org.junit.Assert.assertEquals
import org.junit.Test

class LabelTest {
    @Test
    fun showsThePrice() = assertEquals("Pay 5", label(5))

    @Test
    fun failsOnAnotherPrice() {
        assertEquals("Pay 6", label(5)) // FAILS HERE
    }
}
