import XCTest
@testable import OpenRAIDStorageHelperCore

final class UserClientStatusTests: XCTestCase {
    private func validStatus() -> OpenRAIDUserClientStatus {
        OpenRAIDUserClientStatus(version: 1,
                                 capacityBytes: 64 * 1024 * 1024,
                                 blockSize: 512,
                                 blockCount: 131072,
                                 flags: 0x1,
                                 reserved: 0)
    }

    func testValidStatus() {
        XCTAssertEqual(validateOpenRAIDUserClientStatus(validStatus()), [])
    }

    func testLayoutMatchesCProtocol() {
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.size, 40)
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.alignment, 8)
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.offset(of: \.version), 0)
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.offset(of: \.capacityBytes), 8)
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.offset(of: \.blockSize), 16)
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.offset(of: \.blockCount), 24)
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.offset(of: \.flags), 32)
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientStatus>.offset(of: \.reserved), 36)
    }

    func testRejectsWrongVersion() {
        var status = validStatus(); status.version = 2
        XCTAssertEqual(validateOpenRAIDUserClientStatus(status), [.version])
    }

    func testRejectsWrongGeometry() {
        var status = validStatus(); status.capacityBytes = 1; status.blockSize = 4096; status.blockCount = 1
        XCTAssertEqual(validateOpenRAIDUserClientStatus(status), [.capacity, .blockSize, .blockCount])
    }

    func testRejectsMissingReadOnlyFlag() {
        var status = validStatus(); status.flags = 0
        XCTAssertEqual(validateOpenRAIDUserClientStatus(status), [.readOnlyFlag])
    }
}
