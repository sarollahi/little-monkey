import XCTest
@testable import Shop

final class BadTests: XCTestCase {
    func testIsUnreached() {
        let total: Int = "no number" // BROKEN HERE
        XCTAssertEqual(total, 1)
    }
}
