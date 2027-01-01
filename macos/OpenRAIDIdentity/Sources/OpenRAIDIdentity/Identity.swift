import CryptoKit
import Foundation

/// Whether a device observation is sufficient to derive a persistent identity.
public enum IdentityStability: String, Codable, Equatable, Sendable {
    /// At least one durable hardware identifier (serial or WWN-class value)
    /// and a non-zero capacity are available, so the fingerprint is derived
    /// from durable material only.
    case stable
    /// Neither a serial number nor a WWN-class identifier was available.
    /// The device is listed for diagnostics but has no member fingerprint.
    case unstableNoHardwareIdentifier = "unstable_no_hardware_identifier"
    /// A hardware identifier exists but the capacity is zero or unknown, so a
    /// capacity-bound fingerprint cannot be derived.
    case unstableInvalidCapacity = "unstable_invalid_capacity"
}

/// Interface identity collected from IOKit protocol characteristics and Disk
/// Arbitration device fields. Volatile bus names, paths, and units are not
/// part of this structure.
public struct InterfaceIdentity: Codable, Equatable, Sendable {
    /// Transport protocol (for example "Apple Fabric", "USB", "SATA", "PCI-Express").
    public var protocolName: String?
    /// Physical interconnect from IOKit `Protocol Characteristics`.
    public var interconnect: String?
    /// `Internal`, `External`, or another location string.
    public var location: String?
    public var isInternal: Bool?
    public var isRemovable: Bool?
    public var isSolidState: Bool?

    enum CodingKeys: String, CodingKey {
        case protocolName = "protocol"
        case interconnect
        case location
        case isInternal = "is_internal"
        case isRemovable = "is_removable"
        case isSolidState = "is_solid_state"
    }

    public init(
        protocolName: String? = nil,
        interconnect: String? = nil,
        location: String? = nil,
        isInternal: Bool? = nil,
        isRemovable: Bool? = nil,
        isSolidState: Bool? = nil
    ) {
        self.protocolName = protocolName
        self.interconnect = interconnect
        self.location = location
        self.isInternal = isInternal
        self.isRemovable = isRemovable
        self.isSolidState = isSolidState
    }
}

/// Persistent, hardware-derived identity of a physical whole disk.
///
/// The structure deliberately contains no BSD name, bus path, device path,
/// media UUID, or volume UUID. Those are session-local handles or
/// filesystem-created values and never identify a member.
public struct DeviceIdentity: Codable, Equatable, Sendable {
    /// Normalized serial number from IOKit `Device Characteristics`, or `nil`.
    public var serial: String?
    /// Normalized WWN/NGUID/SAS-address/device-GUID value, or `nil`.
    public var wwn: String?
    public var capacityBytes: UInt64
    /// Logical/preferred block size for informational use; not part of the
    /// fingerprint because some devices allow it to be reconfigured.
    public var blockSizeBytes: UInt64?
    public var interface: InterfaceIdentity
    public var model: String?
    public var revision: String?
    public var mediumType: String?

    enum CodingKeys: String, CodingKey {
        case serial
        case wwn
        case capacityBytes = "capacity_bytes"
        case blockSizeBytes = "block_size_bytes"
        case interface
        case model
        case revision
        case mediumType = "medium_type"
    }

    public init(
        serial: String? = nil,
        wwn: String? = nil,
        capacityBytes: UInt64,
        blockSizeBytes: UInt64? = nil,
        interface: InterfaceIdentity = InterfaceIdentity(),
        model: String? = nil,
        revision: String? = nil,
        mediumType: String? = nil
    ) {
        self.serial = serial
        self.wwn = wwn
        self.capacityBytes = capacityBytes
        self.blockSizeBytes = blockSizeBytes
        self.interface = interface
        self.model = model
        self.revision = revision
        self.mediumType = mediumType
    }

    /// Stability of this identity based on durable identifier and capacity.
    public var stability: IdentityStability {
        if serial == nil && wwn == nil {
            return .unstableNoHardwareIdentifier
        }
        if capacityBytes == 0 {
            return .unstableInvalidCapacity
        }
        return .stable
    }

    /// 32-byte SHA-256 fingerprint for stable identities; `nil` otherwise.
    ///
    /// The fingerprint is suitable for the ODF `device_fingerprint` field.
    public var fingerprint: Data? {
        guard stability == .stable else {
            return nil
        }
        return IdentityFingerprint.compute(for: self)
    }

    /// Lowercase hexadecimal form of ``fingerprint``.
    public var fingerprintHex: String? {
        fingerprint.map(IdentityFingerprint.hex)
    }
}

/// Normalization helpers for identity fields.
public enum IdentityNormalizer {
    /// Remove control characters, trim surrounding whitespace, bound the
    /// length, and return `nil` for an empty result.
    public static func cleanText(_ raw: String?, maxLength: Int = 256) -> String? {
        guard let raw else {
            return nil
        }
        let filtered = String(raw.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) })
        let trimmed = filtered.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            return nil
        }
        return String(trimmed.prefix(maxLength))
    }

    /// Normalize a serial number: control characters removed, surrounding
    /// whitespace trimmed. Case is preserved for display; the fingerprint
    /// upper-cases it.
    public static func normalizeSerial(_ raw: String?) -> String? {
        cleanText(raw)
    }

    /// Normalize a WWN-class identifier to lowercase hexadecimal digits
    /// (8-64 digits), accepting common `0x`, colon, dash, space, and
    /// underscore separators. Returns `nil` for values that are not valid
    /// hexadecimal identifiers.
    public static func normalizeWWN(_ raw: String?) -> String? {
        guard let cleaned = cleanText(raw, maxLength: 128) else {
            return nil
        }
        var text = cleaned.lowercased()
        if text.hasPrefix("0x") {
            text.removeFirst(2)
        }
        let separators: Set<Character> = [":", "-", " ", "_"]
        let digits = String(text.filter { !separators.contains($0) })
        guard digits.count >= 8, digits.count <= 64,
              digits.allSatisfy({ $0.isHexDigit }) else {
            return nil
        }
        return digits
    }
}

/// Canonical encoding and SHA-256 derivation for device fingerprints.
///
/// Version 1 material is the domain string followed by length-prefixed UTF-8
/// fields and the capacity, in this order:
///
/// 1. domain `openraid.macos.identity.v1`
/// 2. normalized serial, upper-cased (empty when absent)
/// 3. normalized WWN, lower-case hex (empty when absent)
/// 4. capacity in bytes, 8-byte big-endian
/// 5. protocol, upper-cased (empty when absent)
/// 6. interconnect, upper-cased (empty when absent)
/// 7. location, upper-cased (empty when absent)
///
/// Each text field is encoded as a 4-byte big-endian UTF-8 byte count followed
/// by the bytes. Excluded values are BSD names, bus/device/media paths, media
/// and volume UUIDs, appearance time, model/revision, medium type, and
/// block size.
public enum IdentityFingerprint {
    public static let domain = "openraid.macos.identity.v1"

    public static func material(for identity: DeviceIdentity) -> Data {
        var data = Data()
        appendField(domain, to: &data)
        appendField(IdentityNormalizer.cleanText(identity.serial)?.uppercased() ?? "", to: &data)
        appendField(identity.wwn ?? "", to: &data)
        var capacity = identity.capacityBytes.bigEndian
        withUnsafeBytes(of: &capacity) { data.append(contentsOf: $0) }
        appendField((identity.interface.protocolName ?? "").uppercased(), to: &data)
        appendField((identity.interface.interconnect ?? "").uppercased(), to: &data)
        appendField((identity.interface.location ?? "").uppercased(), to: &data)
        return data
    }

    public static func compute(for identity: DeviceIdentity) -> Data {
        Data(SHA256.hash(data: material(for: identity)))
    }

    public static func hex(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    private static func appendField(_ text: String, to data: inout Data) {
        let bytes = Array(text.utf8)
        var length = UInt32(bytes.count).bigEndian
        withUnsafeBytes(of: &length) { data.append(contentsOf: $0) }
        data.append(contentsOf: bytes)
    }
}

/// Merge IOKit device/protocol characteristics and Disk Arbitration fields into
/// one identity. Missing fields fall back to the other source; volatile values
/// never contribute.
public enum IdentityMapper {
    public static func identity(from observation: DeviceObservation) -> DeviceIdentity {
        let iokit = observation.deviceCharacteristics
        let protocolInfo = observation.protocolCharacteristics
        let disk = observation.diskArbitration

        let serial = IdentityNormalizer.normalizeSerial(iokit?.serialNumber)
        let wwn = IdentityNormalizer.normalizeWWN(iokit?.wwn)
            ?? IdentityNormalizer.normalizeWWN(protocolInfo?.sasAddress)
            ?? IdentityNormalizer.normalizeWWN(disk?.deviceGUID)

        let diskCapacity = disk?.mediaSize ?? 0
        let capacity = diskCapacity > 0 ? diskCapacity : observation.sizeBytes

        let protocolName = IdentityNormalizer.cleanText(disk?.deviceProtocol)
            ?? IdentityNormalizer.cleanText(protocolInfo?.physicalInterconnect)
        let interconnect = IdentityNormalizer.cleanText(protocolInfo?.physicalInterconnect)
            ?? IdentityNormalizer.cleanText(disk?.deviceProtocol)
        let location = IdentityNormalizer.cleanText(protocolInfo?.physicalInterconnectLocation)
            ?? locationFrom(internal: disk?.deviceInternal)

        let isInternal: Bool?
        if let flag = disk?.deviceInternal {
            isInternal = flag
        } else if let location {
            isInternal = location.caseInsensitiveCompare("Internal") == .orderedSame
        } else {
            isInternal = nil
        }

        let mediumType = IdentityNormalizer.cleanText(iokit?.mediumType)
        let interface = InterfaceIdentity(
            protocolName: protocolName,
            interconnect: interconnect,
            location: location,
            isInternal: isInternal,
            isRemovable: disk?.mediaRemovable ?? observation.isRemovable,
            isSolidState: solidState(from: mediumType)
        )

        return DeviceIdentity(
            serial: serial,
            wwn: wwn,
            capacityBytes: capacity,
            blockSizeBytes: disk?.mediaBlockSize ?? observation.blockSizeBytes,
            interface: interface,
            model: IdentityNormalizer.cleanText(iokit?.productName)
                ?? IdentityNormalizer.cleanText(disk?.deviceModel),
            revision: IdentityNormalizer.cleanText(iokit?.productRevision)
                ?? IdentityNormalizer.cleanText(disk?.deviceRevision),
            mediumType: mediumType
        )
    }

    private static func locationFrom(internal flag: Bool?) -> String? {
        guard let flag else {
            return nil
        }
        return flag ? "Internal" : "External"
    }

    private static func solidState(from mediumType: String?) -> Bool? {
        guard let mediumType else {
            return nil
        }
        if mediumType.caseInsensitiveCompare("Solid State") == .orderedSame {
            return true
        }
        if mediumType.caseInsensitiveCompare("Rotational") == .orderedSame {
            return false
        }
        return nil
    }
}
