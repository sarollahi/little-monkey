import XCTest
@testable import Shop

final class CartTests: XCTestCase {
    func testAdds() throws {
        XCTAssertEqual(try total([1, 2]), 3)
    }

    func testFailsOnTheWrongTotal() throws {
        XCTAssertEqual(try total([1, 2]), 4, "the total") // FAILS HERE
    }

    func testFailsTwice() {
        XCTAssertTrue(false) // FAILS HERE
        XCTAssertNil(1)
    }

    func testIsSkipped() throws {
        throw XCTSkip("later")
    }

    func testFailsWithAnError() throws { // FAILS HERE
        _ = try total([])
    }

    func testWaits() async {
        await Task.yield()
    }
}
