package plain;

import static org.junit.Assert.assertEquals;

import org.junit.Ignore;
import org.junit.Test;

public class SumTest {
    @Test
    public void adds() {
        assertEquals(3, Sum.of(1, 2));
    }

    @Test(timeout = 5000)
    public void failsWithATimeout() {
        assertEquals("the sum", 4, Sum.of(1, 2)); // FAILS HERE
    }

    @Ignore("later")
    @Test
    public void isSkipped() {}
}
