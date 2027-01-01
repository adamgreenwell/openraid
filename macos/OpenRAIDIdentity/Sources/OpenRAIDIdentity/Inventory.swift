import Foundation

/// Whether a member's stable identity is unique in the observed inventory.
public enum IdentityResolution: String, Codable, Equatable, Sendable {
    case unique
    case conflict
}

/// A physical whole disk and its persistent identity.
///
/// `bsdName` is the current session-local handle. It is included so callers
/// can correlate the record with `/dev/diskN` for this boot, but it is never
/// identity material and is not part of the fingerprint.
public struct MemberRecord: Codable, Equatable, Sendable {
    public var bsdName: String
    public var identity: DeviceIdentity
    public var stability: IdentityStability
    /// 64-character lowercase SHA-256 fingerprint, or `nil` when unstable.
    public var fingerprint: String?
    public var resolution: IdentityResolution

    enum CodingKeys: String, CodingKey {
        case bsdName = "bsd_name"
        case identity
        case stability
        case fingerprint
        case resolution
    }

    /// True when the member has a stable hardware identity, no conflict with
    /// another observed device, and therefore may be proposed for import.
    public var isImportEligible: Bool {
        stability == .stable && resolution == .unique && fingerprint != nil
    }

    public init(
        bsdName: String,
        identity: DeviceIdentity,
        stability: IdentityStability,
        fingerprint: String?,
        resolution: IdentityResolution
    ) {
        self.bsdName = bsdName
        self.identity = identity
        self.stability = stability
        self.fingerprint = fingerprint
        self.resolution = resolution
    }
}

/// A BSD-visible media object (whole disk, partition, container, or volume)
/// mapped to the physical whole disk that backs it.
public struct DiskObjectRecord: Codable, Equatable, Sendable {
    /// Session-local BSD name such as `disk4s1` or `disk6`.
    public var bsdName: String
    public var isWhole: Bool
    public var content: String?
    /// BSD name of the backing physical whole disk, or `nil` when none was
    /// found.
    public var backingWholeDiskBSDName: String?
    /// Fingerprint of the backing physical member, or `nil` when the member
    /// is unstable or unmapped.
    public var memberFingerprint: String?
    /// Resolution of the backing member, if mapped.
    public var resolution: IdentityResolution?

    enum CodingKeys: String, CodingKey {
        case bsdName = "bsd_name"
        case isWhole = "is_whole"
        case content
        case backingWholeDiskBSDName = "backing_whole_disk_bsd_name"
        case memberFingerprint = "member_fingerprint"
        case resolution
    }

    public init(
        bsdName: String,
        isWhole: Bool,
        content: String? = nil,
        backingWholeDiskBSDName: String? = nil,
        memberFingerprint: String? = nil,
        resolution: IdentityResolution? = nil
    ) {
        self.bsdName = bsdName
        self.isWhole = isWhole
        self.content = content
        self.backingWholeDiskBSDName = backingWholeDiskBSDName
        self.memberFingerprint = memberFingerprint
        self.resolution = resolution
    }
}

/// Two or more physical disks that share a hardware-identifier value.
public struct IdentityConflict: Codable, Equatable, Sendable {
    /// `fingerprint`, `serial`, or `wwn`.
    public var kind: String
    public var value: String
    public var bsdNames: [String]

    enum CodingKeys: String, CodingKey {
        case kind
        case value
        case bsdNames = "bsd_names"
    }
}

/// A resolved lookup from a requested BSD object to its backing member.
public struct ResolvedMember: Codable, Equatable, Sendable {
    public var requestedBSDName: String
    public var object: DiskObjectRecord
    public var member: MemberRecord

    enum CodingKeys: String, CodingKey {
        case requestedBSDName = "requested_bsd_name"
        case object
        case member
    }
}

/// Result of mapping device and volume observations to persistent identities.
public struct Inventory: Codable, Equatable, Sendable {
    /// Machine-readable schema identifier for JSON consumers.
    public static let schemaIdentifier = "openraid.macos.identity.v1"

    public var schema: String
    public var members: [MemberRecord]
    /// Every observed BSD media object, including whole disks, partitions,
    /// synthesized containers, and volumes, with its backing member mapping.
    public var objects: [DiskObjectRecord]
    /// Duplicate fingerprints/serials/WWNs among physical whole disks.
    public var conflicts: [IdentityConflict]

    /// Build an inventory from point-in-time observations. This is a pure
    /// function; the live collector converts IOKit and Disk Arbitration data
    /// into observations and calls it.
    public static func build(from observations: [DeviceObservation]) -> Inventory {
        let sorted = observations.sorted { naturalLess($0.bsdName, $1.bsdName) }
        let physical = sorted.filter { $0.isPhysicalWhole }

        struct Entry {
            let observation: DeviceObservation
            let identity: DeviceIdentity
            let fingerprint: String?
        }

        let entries: [Entry] = physical.map { observation in
            let identity = IdentityMapper.identity(from: observation)
            return Entry(
                observation: observation,
                identity: identity,
                fingerprint: identity.fingerprintHex
            )
        }

        var conflictMembers = Set<String>()
        var conflicts: [IdentityConflict] = []

        func registerConflict(kind: String, pairs: [(value: String, bsdName: String)]) {
            var groups: [String: [String]] = [:]
            for pair in pairs {
                groups[pair.value, default: []].append(pair.bsdName)
            }
            for (value, names) in groups where names.count > 1 {
                let sortedNames = names.sorted(by: naturalLess)
                conflicts.append(IdentityConflict(kind: kind, value: value, bsdNames: sortedNames))
                conflictMembers.formUnion(sortedNames)
            }
        }

        registerConflict(
            kind: "fingerprint",
            pairs: entries.compactMap { entry in
                entry.fingerprint.map { (value: $0, bsdName: entry.observation.bsdName) }
            }
        )
        registerConflict(
            kind: "serial",
            pairs: entries.compactMap { entry in
                entry.identity.serial.map { (value: $0.uppercased(), bsdName: entry.observation.bsdName) }
            }
        )
        registerConflict(
            kind: "wwn",
            pairs: entries.compactMap { entry in
                entry.identity.wwn.map { (value: $0, bsdName: entry.observation.bsdName) }
            }
        )
        conflicts.sort { $0.kind == $1.kind ? $0.value < $1.value : $0.kind < $1.kind }

        var members: [MemberRecord] = []
        var memberByBSD: [String: MemberRecord] = [:]
        for entry in entries {
            let resolution: IdentityResolution =
                conflictMembers.contains(entry.observation.bsdName) ? .conflict : .unique
            let record = MemberRecord(
                bsdName: entry.observation.bsdName,
                identity: entry.identity,
                stability: entry.identity.stability,
                fingerprint: entry.fingerprint,
                resolution: resolution
            )
            members.append(record)
            memberByBSD[record.bsdName] = record
        }

        var objects: [DiskObjectRecord] = []
        for observation in sorted {
            let backingName: String?
            if observation.isPhysicalWhole {
                backingName = observation.bsdName
            } else {
                backingName = observation.backingWholeDiskBSDName
            }
            let member = backingName.flatMap { memberByBSD[$0] }
            objects.append(
                DiskObjectRecord(
                    bsdName: observation.bsdName,
                    isWhole: observation.isWhole,
                    content: observation.content,
                    backingWholeDiskBSDName: member?.bsdName,
                    memberFingerprint: member?.fingerprint,
                    resolution: member?.resolution
                )
            )
        }

        return Inventory(
            schema: schemaIdentifier,
            members: members,
            objects: objects,
            conflicts: conflicts
        )
    }

    /// Look up an observed BSD object by its session-local name.
    public func object(forBSDName bsdName: String) -> DiskObjectRecord? {
        objects.first { $0.bsdName == bsdName }
    }

    /// Resolve a BSD whole disk or volume object to its backing physical
    /// member. Returns `nil` when the object is unknown or has no physical
    /// whole-disk backing.
    public func member(forBSDName bsdName: String) -> MemberRecord? {
        guard let object = object(forBSDName: bsdName),
              let backing = object.backingWholeDiskBSDName else {
            return nil
        }
        return members.first { $0.bsdName == backing }
    }

    /// Resolve a BSD object and return both the object mapping and the backing
    /// member record.
    public func resolvedMember(forBSDName bsdName: String) -> ResolvedMember? {
        guard let object = object(forBSDName: bsdName),
              let member = member(forBSDName: bsdName) else {
            return nil
        }
        return ResolvedMember(requestedBSDName: bsdName, object: object, member: member)
    }

    /// All physical members whose fingerprint equals the given value.
    public func members(byFingerprint fingerprint: String) -> [MemberRecord] {
        members.filter { $0.fingerprint == fingerprint }
    }

    /// The single physical member for a fingerprint, or `nil` when unknown or
    /// duplicated.
    public func uniqueMember(byFingerprint fingerprint: String) -> MemberRecord? {
        let matches = members(byFingerprint: fingerprint)
        return matches.count == 1 ? matches[0] : nil
    }

    /// Members that may be proposed for import.
    public var importEligibleMembers: [MemberRecord] {
        members.filter(\.isImportEligible)
    }
}

/// Compare BSD-style names so `disk2` sorts before `disk10` and `disk2s1`
/// sorts before `disk2s2`.
func naturalLess(_ lhs: String, _ rhs: String) -> Bool {
    let left = Array(lhs.lowercased())
    let right = Array(rhs.lowercased())
    var i = 0
    var j = 0
    while i < left.count && j < right.count {
        let l = left[i]
        let r = right[j]
        if l.isNumber && r.isNumber {
            var leftValue = 0
            while i < left.count, let digit = left[i].wholeNumberValue {
                leftValue = leftValue * 10 + digit
                i += 1
            }
            var rightValue = 0
            while j < right.count, let digit = right[j].wholeNumberValue {
                rightValue = rightValue * 10 + digit
                j += 1
            }
            if leftValue != rightValue {
                return leftValue < rightValue
            }
        } else {
            if l != r {
                return l < r
            }
            i += 1
            j += 1
        }
    }
    return left.count < right.count
}
