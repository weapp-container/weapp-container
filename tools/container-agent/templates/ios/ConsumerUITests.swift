import XCTest

final class ConsumerUITests: XCTestCase {
    func testProjectLoads() {
        let app = XCUIApplication(bundleIdentifier: "__BUNDLE_ID__")
        app.launch()
        let status = app.staticTexts["project-status"]
        let finishedLoading = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: status)
        XCTAssertEqual(XCTWaiter.wait(for: [finishedLoading], timeout: 15), .completed)
    }
}
