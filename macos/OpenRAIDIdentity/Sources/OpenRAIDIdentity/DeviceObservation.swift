import Foundation

/// The IOKit `Device Characteristics` dictionary of a storage device.
///
/// These values come from the nearest backing storage-device ancestor in the
/// IOKit registry. Only the fields used for identity or informational display
/// are modelled; the collector does not copy the whole dictionary.
public struct DeviceCharacteristics: Codable, Equatable, Sendable {
    public var serialNumber: String?
    public var productName: String?
    public var productRevision: String?
    public var mediumType: String?
    /// A WWN/NGUID-like identifier if the device publishes one under a known
    /// `Device Characteristics` key. `nil` when the device does not.
    public var wwn: String?

    enum CodingKeys: String, CodingKey {
        case serialNumber = "serial_number"
        case productName = "product_name"
        case productRevision = "product_revision"
        case mediumType = "medium_type"
        case wwn
    }

    public init(
        serialNumber: String? = nil,
        productName: String? = nil,
        productRevision: String? = nil,
        mediumType: String? = nil,
        wwn: String? = nil
    ) {
        self.serialNumber = serialNumber
        self.productName = productName
        self.productRevision = productRevision
        self.mediumType = mediumType
        self.wwn = wwn
    }
}

/// The IOKit `Protocol Characteristics` dictionary of a storage device.
public struct ProtocolCharacteristics: Codable, Equatable, Sendable {
    public var physicalInterconnect: String?
    public var physicalInterconnectLocation: String?
    /// A SAS address if the device publishes one. Treated as a WWN-class
    /// hardware identifier.
    public var sasAddress: String?

    enum CodingKeys: String, CodingKey {
        case physicalInterconnect = "physical_interconnect"
        case physicalInterconnectLocation = "physical_interconnect_location"
        case sasAddress = "sas_address"
    }

    public init(
        physicalInterconnect: String? = nil,
        physicalInterconnectLocation: String? = nil,
        sasAddress: String? = nil
    ) {
        self.physicalInterconnect = physicalInterconnect
        self.physicalInterconnectLocation = physicalInterconnectLocation
        self.sasAddress = sasAddress
    }
}

/// Disk Arbitration description fields used by the identity mapper.
///
/// `busName`, `busPath`, `devicePath`, and `appearanceTime` are volatile
/// session/topology values. They are retained on the observation so tests can
/// prove they do not affect the fingerprint; they are never written to the
/// identity records.
public struct DiskArbitrationDescription: Codable, Equatable, Sendable {
    public var mediaSize: UInt64?
    public var mediaBlockSize: UInt64?
    public var mediaWhole: Bool?
    public var mediaContent: String?
    public var mediaName: String?
    public var mediaUUID: String?
    public var volumeUUID: String?
    public var deviceProtocol: String?
    public var deviceModel: String?
    public var deviceRevision: String?
    public var deviceInternal: Bool?
    public var deviceGUID: String?
    public var mediaRemovable: Bool?
    public var mediaEjectable: Bool?
    public var busName: String?
    public var busPath: String?
    public var devicePath: String?
    public var appearanceTime: Double?

    enum CodingKeys: String, CodingKey {
        case mediaSize = "media_size"
        case mediaBlockSize = "media_block_size"
        case mediaWhole = "media_whole"
        case mediaContent = "media_content"
        case mediaName = "media_name"
        case mediaUUID = "media_uuid"
        case volumeUUID = "volume_uuid"
        case deviceProtocol = "device_protocol"
        case deviceModel = "device_model"
        case deviceRevision = "device_revision"
        case deviceInternal = "device_internal"
        case deviceGUID = "device_guid"
        case mediaRemovable = "media_removable"
        case mediaEjectable = "media_ejectable"
        case busName = "bus_name"
        case busPath = "bus_path"
        case devicePath = "device_path"
        case appearanceTime = "appearance_time"
    }

    public init(
        mediaSize: UInt64? = nil,
        mediaBlockSize: UInt64? = nil,
        mediaWhole: Bool? = nil,
        mediaContent: String? = nil,
        mediaName: String? = nil,
        mediaUUID: String? = nil,
        volumeUUID: String? = nil,
        deviceProtocol: String? = nil,
        deviceModel: String? = nil,
        deviceRevision: String? = nil,
        deviceInternal: Bool? = nil,
        deviceGUID: String? = nil,
        mediaRemovable: Bool? = nil,
        mediaEjectable: Bool? = nil,
        busName: String? = nil,
        busPath: String? = nil,
        devicePath: String? = nil,
        appearanceTime: Double? = nil
    ) {
        self.mediaSize = mediaSize
        self.mediaBlockSize = mediaBlockSize
        self.mediaWhole = mediaWhole
        self.mediaContent = mediaContent
        self.mediaName = mediaName
        self.mediaUUID = mediaUUID
        self.volumeUUID = volumeUUID
        self.deviceProtocol = deviceProtocol
        self.deviceModel = deviceModel
        self.deviceRevision = deviceRevision
        self.deviceInternal = deviceInternal
        self.deviceGUID = deviceGUID
        self.mediaRemovable = mediaRemovable
        self.mediaEjectable = mediaEjectable
        self.busName = busName
        self.busPath = busPath
        self.devicePath = devicePath
        self.appearanceTime = appearanceTime
    }
}

/// One BSD-visible media object as observed from IOKit and Disk Arbitration.
///
/// An observation is a point-in-time snapshot. Identity derivation uses only
/// the durable hardware and interface fields; `bsdName` and the backing-media
/// topology are session-local handles used to map objects to a physical whole
/// disk. The collector in ``MacOSCollector`` produces observations from the
/// live registry; tests construct them directly (for example with a different
/// BSD name, bus path, or media UUID) to exercise the pure mapping layer.
public struct DeviceObservation: Codable, Equatable, Sendable {
    /// Session-local BSD name such as `disk4` or `disk4s1`. Never identity.
    public var bsdName: String
    /// Whether this IOMedia is a whole disk (`Whole == true`).
    public var isWhole: Bool
    /// Whether this IOMedia is a physical whole disk backed by a storage
    /// device in IOKit, as opposed to a synthesized whole disk such as an APFS
    /// container.
    public var isPhysicalWhole: Bool
    public var sizeBytes: UInt64
    public var blockSizeBytes: UInt64?
    public var content: String?
    /// BSD name of the physical whole disk that backs this object, derived by
    /// walking IOKit parents. `nil` when no physical whole disk backs it.
    public var backingWholeDiskBSDName: String?
    public var isRemovable: Bool?
    public var isEjectable: Bool?
    public var deviceCharacteristics: DeviceCharacteristics?
    public var protocolCharacteristics: ProtocolCharacteristics?
    public var diskArbitration: DiskArbitrationDescription?

    enum CodingKeys: String, CodingKey {
        case bsdName = "bsd_name"
        case isWhole = "is_whole"
        case isPhysicalWhole = "is_physical_whole"
        case sizeBytes = "size_bytes"
        case blockSizeBytes = "block_size_bytes"
        case content
        case backingWholeDiskBSDName = "backing_whole_disk_bsd_name"
        case isRemovable = "is_removable"
        case isEjectable = "is_ejectable"
        case deviceCharacteristics = "device_characteristics"
        case protocolCharacteristics = "protocol_characteristics"
        case diskArbitration = "disk_arbitration"
    }

    public init(
        bsdName: String,
        isWhole: Bool,
        isPhysicalWhole: Bool,
        sizeBytes: UInt64,
        blockSizeBytes: UInt64? = nil,
        content: String? = nil,
        backingWholeDiskBSDName: String? = nil,
        isRemovable: Bool? = nil,
        isEjectable: Bool? = nil,
        deviceCharacteristics: DeviceCharacteristics? = nil,
        protocolCharacteristics: ProtocolCharacteristics? = nil,
        diskArbitration: DiskArbitrationDescription? = nil
    ) {
        self.bsdName = bsdName
        self.isWhole = isWhole
        self.isPhysicalWhole = isPhysicalWhole
        self.sizeBytes = sizeBytes
        self.blockSizeBytes = blockSizeBytes
        self.content = content
        self.backingWholeDiskBSDName = backingWholeDiskBSDName
        self.isRemovable = isRemovable
        self.isEjectable = isEjectable
        self.deviceCharacteristics = deviceCharacteristics
        self.protocolCharacteristics = protocolCharacteristics
        self.diskArbitration = diskArbitration
    }
}
