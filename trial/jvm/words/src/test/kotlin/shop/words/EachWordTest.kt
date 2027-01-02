package shop.words

import kotlin.test.Test
import kotlin.test.assertEquals
import org.junit.runner.RunWith
import org.junit.runners.Parameterized

@RunWith(Parameterized::class)
class EachWordTest(private val word: String, private val length: Int) {
    @Test
    fun hasItsLength() = assertEquals(length, word.length)

    @Test
    internal fun hidesAndHasValues() {}

    @Test
    fun failsForSome() {
        assertEquals(3, word.length) // FAILS HERE
    }

    companion object {
        @JvmStatic
        @Parameterized.Parameters(name = "{index}: {0}")
        fun words() = listOf(arrayOf<Any>("one", 3), arrayOf<Any>("three", 5))
    }
}
