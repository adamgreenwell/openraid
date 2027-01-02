// Read-only user-client status structure shared with the DriverKit dext.
// The field order and types must match OpenRAIDUserClientProtocol.h.
public struct OpenRAIDUserClientStatus: Equatable {
    public var version: UInt64
    public var capacityBytes: UInt64
    public var blockSize: UInt64
    public var blockCount: UInt64
    public var flags: UInt32
    public var reserved: UInt32

    public init(version: UInt64 = 0,
                capacityBytes: UInt64 = 0,
                blockSize: UInt64 = 0,
                blockCount: UInt64 = 0,
                flags: UInt32 = 0,
                reserved: UInt32 = 0) {
        self.version = version
        self.capacityBytes = capacityBytes
        self.blockSize = blockSize
        self.blockCount = blockCount
        self.flags = flags
        self.reserved = reserved
    }
}

public let openRAIDUserClientSelectorGetStatus: UInt32 = 0
public let openRAIDUserClientSelectorReadSector: UInt32 = 1
public let openRAIDUserClientSelectorGetTargetConfig: UInt32 = 2
public let openRAIDUserClientSelectorReadSectorsAsync: UInt32 = 3
public let openRAIDUserClientSelectorCancelRequest: UInt32 = 4
public let openRAIDUserClientMaxReadBlocks: UInt64 = 8
public let openRAIDUserClientAsyncCompletionWords: UInt64 = 16
public let openRAIDUserClientAsyncHeaderWords: UInt64 = 5
public let openRAIDUserClientAsyncMaxPayloadBytes: UInt64 = 88
public let openRAIDUserClientMaxAsyncDelayMs: UInt64 = 10000
public let openRAIDUserClientStatusVersion: UInt64 = 1
public let openRAIDUserClientFlagReadOnly: UInt32 = 0x1
public let openRAIDExpectedCapacityBytes: UInt64 = 64 * 1024 * 1024
public let openRAIDExpectedBlockSize: UInt64 = 512

public enum OpenRAIDUserClientStatusProblem: Equatable {
    case version
    case capacity
    case blockSize
    case blockCount
    case readOnlyFlag
}

public func validateOpenRAIDUserClientStatus(_ status: OpenRAIDUserClientStatus) -> [OpenRAIDUserClientStatusProblem] {
    var problems: [OpenRAIDUserClientStatusProblem] = []
    if status.version != openRAIDUserClientStatusVersion { problems.append(.version) }
    if status.capacityBytes != openRAIDExpectedCapacityBytes { problems.append(.capacity) }
    if status.blockSize != openRAIDExpectedBlockSize { problems.append(.blockSize) }
    if status.blockCount != openRAIDExpectedCapacityBytes / openRAIDExpectedBlockSize { problems.append(.blockCount) }
    if (status.flags & openRAIDUserClientFlagReadOnly) == 0 { problems.append(.readOnlyFlag) }
    return problems
}

public func openRAIDExpectedSectorPattern(lba: UInt64, blocks: UInt64) -> [UInt8] {
    let byteCount = Int(blocks * 512)
    let base = lba * 512
    var out = [UInt8](repeating: 0, count: byteCount)
    for i in 0..<byteCount {
        out[i] = UInt8((((base + UInt64(i)) * 13) + 7) & 0xFF)
    }
    return out
}

public func openRAIDReadBoundsValid(lba: UInt64, blocks: UInt64) -> Bool {
    guard blocks > 0, blocks <= openRAIDUserClientMaxReadBlocks, lba < openRAIDExpectedCapacityBytes / openRAIDExpectedBlockSize else { return false }
    return blocks <= (openRAIDExpectedCapacityBytes / openRAIDExpectedBlockSize) - lba
}

public struct OpenRAIDUserClientTargetConfig: Equatable {
    public var targetID: UInt64
    public var lun: UInt64
    public var targetCount: UInt64
    public var lunCount: UInt64
    public var capacityBytes: UInt64
    public var blockSize: UInt64
    public var flags: UInt32
    public var reserved: UInt32

    public init(targetID: UInt64 = 0, lun: UInt64 = 0, targetCount: UInt64 = 0, lunCount: UInt64 = 0,
                capacityBytes: UInt64 = 0, blockSize: UInt64 = 0, flags: UInt32 = 0, reserved: UInt32 = 0) {
        self.targetID = targetID; self.lun = lun; self.targetCount = targetCount; self.lunCount = lunCount
        self.capacityBytes = capacityBytes; self.blockSize = blockSize; self.flags = flags; self.reserved = reserved
    }
}

public func validateOpenRAIDTargetConfig(_ config: OpenRAIDUserClientTargetConfig) -> Bool {
    return config.targetID == 0 && config.lun == 0 && config.targetCount == 1 && config.lunCount == 1 &&
        config.capacityBytes == openRAIDExpectedCapacityBytes && config.blockSize == openRAIDExpectedBlockSize &&
        (config.flags & openRAIDUserClientFlagReadOnly) != 0
}
