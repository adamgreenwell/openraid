import Foundation

/// Bounded exponential backoff used while waiting for the dext to reappear.
public struct ReconnectPolicy: Equatable {
    public let initialDelay: TimeInterval
    public let maximumDelay: TimeInterval
    public let multiplier: Double

    public init(initialDelay: TimeInterval = 0.25,
                maximumDelay: TimeInterval = 5.0,
                multiplier: Double = 2.0) {
        precondition(initialDelay > 0, "initialDelay must be positive")
        precondition(maximumDelay >= initialDelay, "maximumDelay must be at least initialDelay")
        precondition(multiplier >= 1, "multiplier must be at least 1")
        self.initialDelay = initialDelay
        self.maximumDelay = maximumDelay
        self.multiplier = multiplier
    }

    /// Delay before retry number `attempt` (0-based).
    public func delay(forAttempt attempt: Int) -> TimeInterval {
        guard attempt > 0 else { return initialDelay }
        var delay = initialDelay
        for _ in 0..<attempt {
            delay *= multiplier
            if delay >= maximumDelay { return maximumDelay }
        }
        return min(delay, maximumDelay)
    }
}

public struct AsyncReadRequest: Equatable {
    public let requestID: UInt64
    public let lba: UInt64
    public let blocks: UInt64
}

public enum AsyncRequestAdmission: Equatable {
    case admitted(AsyncReadRequest)
    case invalidBounds
    case queueFull
}

/// Bounded table of in-flight read requests implementing the completion-once
/// rule from `specs/macos-driverkit-adapter.md`.
///
/// The first terminal transition (completion, cancellation, or timeout) removes
/// the record and hands the request to exactly one caller. Every later reply or
/// notification for that request ID finds no record and is discarded.
public final class AsyncRequestTable {
    public let maxOutstanding: Int
    public let blockCount: UInt64
    public let maxBlocks: UInt64

    private var nextRequestID: UInt64 = 1
    private var pending: [UInt64: AsyncReadRequest] = [:]

    public init(maxOutstanding: Int = 32,
                blockCount: UInt64 = openRAIDExpectedCapacityBytes / openRAIDExpectedBlockSize,
                maxBlocks: UInt64 = openRAIDUserClientMaxReadBlocks) {
        precondition(maxOutstanding > 0, "maxOutstanding must be positive")
        self.maxOutstanding = maxOutstanding
        self.blockCount = blockCount
        self.maxBlocks = maxBlocks
    }

    public var outstandingCount: Int { pending.count }
    public var outstandingRequestIDs: [UInt64] { pending.keys.sorted() }

    /// Admit a validated read and assign a monotonic request ID.
    public func admit(lba: UInt64, blocks: UInt64) -> AsyncRequestAdmission {
        guard blocks > 0, blocks <= maxBlocks, lba < blockCount, blocks <= blockCount - lba else {
            return .invalidBounds
        }
        guard pending.count < maxOutstanding else {
            return .queueFull
        }
        var id = nextRequestID
        while pending[id] != nil { id &+= 1 }
        nextRequestID = id &+ 1
        let request = AsyncReadRequest(requestID: id, lba: lba, blocks: blocks)
        pending[id] = request
        return .admitted(request)
    }

    /// Grant the completion transition. Returns the request exactly once.
    public func complete(requestID: UInt64) -> AsyncReadRequest? {
        pending.removeValue(forKey: requestID)
    }

    /// Grant the cancellation transition. Returns nil for unknown, completed,
    /// cancelled, or timed-out requests.
    public func cancel(requestID: UInt64) -> AsyncReadRequest? {
        pending.removeValue(forKey: requestID)
    }

    /// Grant the timeout transition. Returns nil for unknown, completed,
    /// cancelled, or timed-out requests.
    public func timeout(requestID: UInt64) -> AsyncReadRequest? {
        pending.removeValue(forKey: requestID)
    }
}
