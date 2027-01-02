import Testing
@testable import Shop

@Suite("All rows")
struct RowsTests {
    @Test("adds a row") func adds() throws {
        #expect(try total([1]) == 1)
    }

    @Test func failsOnTheWrongCount() throws {
        #expect(try total([1, 1]) == 3) // FAILS HERE
    }

    @Test("fails with a title of its own") func failsWithATitle() {
        #expect(1 == 2, "not the same") // FAILS HERE
    }

    @Test(.disabled("later")) func isSkipped() {}

    @Test(arguments: [1, 2, 3]) func takes(value: Int) {
        #expect(value > 0)
    }

    @Test(arguments: [1, 2]) func failsForSome(value: Int) {
        #expect(value < 2) // FAILS HERE
    }

    @Test func failsWithAnError() throws { // FAILS HERE
        _ = try total([])
    }

    @Test func passesAsItIsKnown() {
        withKnownIssue { #expect(Bool(false)) }
    }

    struct Empty {
        @Test func says() {}
    }
}

@Test func standsAlone() {}

@Test func failsAlone() throws {
    let none: Int? = nil
    _ = try #require(none) // FAILS HERE
}

@Test func `counts "any" words, too`() {}

@Suite struct Named {
    @Test func `fails on "any" other words`() {
        #expect(1 == 2) // FAILS HERE
    }

    @Test func comesAfterThat() {}
}
