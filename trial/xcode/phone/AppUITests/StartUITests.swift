import XCTest

final class StartUITests: XCTestCase {
    @MainActor
    func testStarts() {
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.staticTexts["Shop"].waitForExistence(timeout: 10))
    }

    @MainActor
    func testFailsToFindMore() {
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.staticTexts["More"].exists) // FAILS HERE
    }
}
