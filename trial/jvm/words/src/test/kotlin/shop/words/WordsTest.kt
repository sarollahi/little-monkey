package shop.words

import kotlin.test.Ignore
import kotlin.test.Test
import kotlin.test.assertEquals

class WordsTest {
    @Test
    fun counts() = assertEquals(2, count("two words"))

    @Test
    fun `counts words, and odd ones (too)`() {}

    @Test
    fun `fails on a text - with spaces`() {
        assertEquals(1, count("two words")) // FAILS HERE
    }

    @Ignore
    @Test
    fun isSkipped() {}

    @Test
    internal fun hides() {}

    @Test
    fun failsWithAnError() {
        error("nothing") // FAILS HERE
    }
}

class OtherWordsTest {
    @Test
    fun isInTheSameFile() {}
}
