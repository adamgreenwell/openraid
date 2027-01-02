import XCTest
@testable import OpenRAIDStorageHelperCore

final class ServiceSupportTests: XCTestCase {
    func testReconnectPolicyBacksOffAndCaps() {
        let policy = ReconnectPolicy(initialDelay: 0.25, maximumDelay: 2.0, multiplier: 2.0)
        XCTAssertEqual(policy.delay(forAttempt: 0), 0.25)
        XCTAssertEqual(policy.delay(forAttempt: 1), 0.5)
        XCTAssertEqual(policy.delay(forAttempt: 2), 1.0)
        XCTAssertEqual(policy.delay(forAttempt: 3), 2.0)
        XCTAssertEqual(policy.delay(forAttempt: 4), 2.0)
        XCTAssertEqual(policy.delay(forAttempt: 100), 2.0)
        XCTAssertEqual(ReconnectPolicy().initialDelay, 0.25)
        XCTAssertEqual(ReconnectPolicy().maximumDelay, 5.0)
    }

    func testAsyncRequestAdmissionBoundsAndCapacity() {
        let table = AsyncRequestTable(maxOutstanding: 2)
        XCTAssertEqual(table.admit(lba: 0, blocks: 0), .invalidBounds)
        XCTAssertEqual(table.admit(lba: 0, blocks: 9), .invalidBounds)
        XCTAssertEqual(table.admit(lba: 131071, blocks: 2), .invalidBounds)
        guard case .admitted(let first) = table.admit(lba: 0, blocks: 1) else {
            return XCTFail("first request was not admitted")
        }
        XCTAssertEqual(first.requestID, 1)
        XCTAssertEqual(first.lba, 0)
        XCTAssertEqual(first.blocks, 1)
        guard case .admitted(let second) = table.admit(lba: 131071, blocks: 1) else {
            return XCTFail("second request was not admitted")
        }
        XCTAssertEqual(second.requestID, 2)
        XCTAssertEqual(table.outstandingCount, 2)
        XCTAssertEqual(table.outstandingRequestIDs, [1, 2])
        XCTAssertEqual(table.admit(lba: 0, blocks: 1), .queueFull)
        XCTAssertEqual(table.complete(requestID: first.requestID), first)
        XCTAssertEqual(table.outstandingCount, 1)
        guard case .admitted(let third) = table.admit(lba: 5, blocks: 2) else {
            return XCTFail("request after completion was not admitted")
        }
        XCTAssertEqual(third.requestID, 3)
        XCTAssertEqual(table.outstandingCount, 2)
    }

    func testCompletionOnceIgnoresDuplicateAndLateReplies() {
        let table = AsyncRequestTable()
        guard case .admitted(let request) = table.admit(lba: 10, blocks: 2) else {
            return XCTFail("request was not admitted")
        }
        XCTAssertEqual(table.complete(requestID: request.requestID), request)
        XCTAssertNil(table.complete(requestID: request.requestID))
        XCTAssertNil(table.cancel(requestID: request.requestID))
        XCTAssertNil(table.timeout(requestID: request.requestID))
        XCTAssertEqual(table.outstandingCount, 0)
    }

    func testCancelAndTimeoutRemoveExactlyOnce() {
        let table = AsyncRequestTable()
        guard case .admitted(let cancelMe) = table.admit(lba: 0, blocks: 1),
              case .admitted(let timeoutMe) = table.admit(lba: 1, blocks: 1),
              case .admitted(let normal) = table.admit(lba: 2, blocks: 1) else {
            return XCTFail("requests were not admitted")
        }
        XCTAssertEqual(table.cancel(requestID: cancelMe.requestID), cancelMe)
        XCTAssertNil(table.complete(requestID: cancelMe.requestID))
        XCTAssertNil(table.cancel(requestID: cancelMe.requestID))
        XCTAssertEqual(table.timeout(requestID: timeoutMe.requestID), timeoutMe)
        XCTAssertNil(table.complete(requestID: timeoutMe.requestID))
        XCTAssertEqual(table.complete(requestID: normal.requestID), normal)
        XCTAssertEqual(table.outstandingCount, 0)
        XCTAssertNil(table.cancel(requestID: 9999))
        XCTAssertNil(table.timeout(requestID: 9999))
    }

    func testRequestIDsAreMonotonic() {
        let table = AsyncRequestTable(maxOutstanding: 2)
        guard case .admitted(let first) = table.admit(lba: 0, blocks: 1),
              case .admitted(let second) = table.admit(lba: 1, blocks: 1) else {
            return XCTFail("requests were not admitted")
        }
        XCTAssertLessThan(first.requestID, second.requestID)
        XCTAssertNotEqual(first.requestID, second.requestID)
        _ = table.complete(requestID: first.requestID)
        guard case .admitted(let third) = table.admit(lba: 2, blocks: 1) else {
            return XCTFail("request after completion was not admitted")
        }
        XCTAssertGreaterThan(third.requestID, second.requestID)
        XCTAssertNotEqual(third.requestID, second.requestID)
        XCTAssertEqual(table.outstandingRequestIDs, [second.requestID, third.requestID])
    }
}
