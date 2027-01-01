import XCTest
import OpenRAIDIdentity

final class MacOSCollectorTests: XCTestCase {
    func testLiveInventoryHasMembersAndConsistentMapping() throws {
        let observations = try MacOSCollector.observe()
        XCTAssertFalse(observations.isEmpty, "expected BSD-visible media on this Mac")
        let inventory = Inventory.build(from: observations)
        XCTAssertFalse(inventory.members.isEmpty, "expected at least one physical whole disk")

        for member in inventory.members {
            XCTAssertTrue(member.bsdName.hasPrefix("disk"), "unexpected BSD name: \(member.bsdName)")
            XCTAssertEqual(
                inventory.object(forBSDName: member.bsdName)?.backingWholeDiskBSDName,
                member.bsdName
            )
            XCTAssertEqual(
                inventory.member(forBSDName: member.bsdName)?.fingerprint,
                member.fingerprint
            )
            if member.stability == .stable {
                XCTAssertNotNil(member.fingerprint)
                XCTAssertEqual(member.fingerprint?.count, 64)
                XCTAssertTrue(member.fingerprint?.allSatisfy { $0.isHexDigit } ?? false)
            } else {
                XCTAssertNil(member.fingerprint)
                XCTAssertFalse(member.isImportEligible)
            }
            XCTAssertEqual(
                member.isImportEligible,
                member.stability == .stable
                    && member.resolution == .unique
                    && member.fingerprint != nil
            )
        }
        for object in inventory.objects {
            if let backing = object.backingWholeDiskBSDName {
                XCTAssertNotNil(
                    inventory.member(forBSDName: backing),
                    "object \(object.bsdName) maps to unknown member \(backing)"
                )
            }
        }
        let resolved = try XCTUnwrap(
            inventory.resolvedMember(forBSDName: inventory.members[0].bsdName)
        )
        XCTAssertEqual(resolved.member.bsdName, inventory.members[0].bsdName)
    }

    func testLiveCollectorUsesIOKitClassificationAndDiskArbitration() throws {
        let observations = try MacOSCollector.observe()
        let physical = observations.filter(\.isPhysicalWhole)
        XCTAssertFalse(physical.isEmpty, "expected at least one physical whole disk")
        for observation in physical {
            XCTAssertNotNil(
                observation.diskArbitration,
                "missing Disk Arbitration description for \(observation.bsdName)"
            )
            XCTAssertEqual(observation.backingWholeDiskBSDName, observation.bsdName)
        }
        // Disk Arbitration supplies the protocol/model/interface fields; at
        // least one physical disk must expose them. IOKit serials and
        // characteristics are exercised by the identity tests and the live
        // fingerprint run when the device publishes them.
        XCTAssertTrue(
            physical.contains { $0.diskArbitration?.deviceModel != nil || $0.diskArbitration?.deviceProtocol != nil },
            "expected Disk Arbitration device description on at least one physical disk"
        )
    }

    func testLiveFingerprintsStableAcrossConsecutiveCollections() throws {
        let first = Inventory.build(from: try MacOSCollector.observe())
        let second = Inventory.build(from: try MacOSCollector.observe())
        XCTAssertFalse(first.members.isEmpty)
        for member in first.members {
            guard let fingerprint = member.fingerprint else {
                continue
            }
            let match = try XCTUnwrap(
                second.uniqueMember(byFingerprint: fingerprint),
                "fingerprint \(fingerprint) from \(member.bsdName) missing on second collection"
            )
            XCTAssertEqual(match.identity.serial, member.identity.serial)
            XCTAssertEqual(match.identity.capacityBytes, member.identity.capacityBytes)
            XCTAssertEqual(match.identity.interface.protocolName, member.identity.interface.protocolName)
            XCTAssertEqual(match.identity.interface.interconnect, member.identity.interface.interconnect)
            XCTAssertEqual(match.identity.interface.location, member.identity.interface.location)
        }
    }
}
