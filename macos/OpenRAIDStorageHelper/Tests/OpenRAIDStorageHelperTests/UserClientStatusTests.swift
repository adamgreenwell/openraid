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

    func testSectorPattern() {
        let sector0 = openRAIDExpectedSectorPattern(lba: 0, blocks: 1)
        XCTAssertEqual(Array(sector0.prefix(8)), [0x07, 0x14, 0x21, 0x2E, 0x3B, 0x48, 0x55, 0x62])
        let last = openRAIDExpectedSectorPattern(lba: 131071, blocks: 1)
        XCTAssertEqual(last.first, 0x07)
        XCTAssertEqual(last.last, 0xFA)
    }

    func testTargetConfigLayoutAndValidation() {
        XCTAssertEqual(MemoryLayout<OpenRAIDUserClientTargetConfig>.size, 56)
        let config = OpenRAIDUserClientTargetConfig(targetID: 0, lun: 0, targetCount: 1, lunCount: 1,
                                                    capacityBytes: 64 * 1024 * 1024, blockSize: 512,
                                                    flags: 0x1, reserved: 0)
        XCTAssertTrue(validateOpenRAIDTargetConfig(config))
        var missingLun = config; missingLun.lunCount = 0
        XCTAssertFalse(validateOpenRAIDTargetConfig(missingLun))
        var writable = config; writable.flags = 0
        XCTAssertFalse(validateOpenRAIDTargetConfig(writable))
    }

    func testReadBounds() {
        XCTAssertTrue(openRAIDReadBoundsValid(lba: 0, blocks: 1))
        XCTAssertTrue(openRAIDReadBoundsValid(lba: 131071, blocks: 1))
        XCTAssertFalse(openRAIDReadBoundsValid(lba: 131071, blocks: 2))
        XCTAssertFalse(openRAIDReadBoundsValid(lba: 0, blocks: 0))
        XCTAssertFalse(openRAIDReadBoundsValid(lba: 0, blocks: 9))
    }

    func testAsyncCompletionLayout() {
        XCTAssertEqual(openRAIDUserClientSelectorReadSectorsAsync, 3)
        XCTAssertEqual(openRAIDUserClientSelectorCancelRequest, 4)
        XCTAssertEqual(openRAIDUserClientAsyncCompletionWords, 16)
        XCTAssertEqual(openRAIDUserClientAsyncHeaderWords, 5)
        XCTAssertEqual(openRAIDUserClientAsyncMaxPayloadBytes, 88)
        XCTAssertEqual(openRAIDUserClientMaxAsyncDelayMs, 10000)
        // 5 header words + 11 payload words = the 16-word async completion array.
        XCTAssertEqual(openRAIDUserClientAsyncHeaderWords + openRAIDUserClientAsyncMaxPayloadBytes / 8,
                       openRAIDUserClientAsyncCompletionWords)
    }
}
