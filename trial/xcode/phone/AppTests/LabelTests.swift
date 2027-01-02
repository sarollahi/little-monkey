import Testing
@testable import App

struct LabelTests {
    @Test func showsThePrice() {
        #expect(label(5) == "Pay 5")
    }

    @Test func failsOnAnotherPrice() {
        #expect(label(5) == "Pay 6") // FAILS HERE
    }
}
