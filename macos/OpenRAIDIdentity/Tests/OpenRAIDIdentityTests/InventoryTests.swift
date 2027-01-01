import XCTest
import OpenRAIDIdentity

final class InventoryTests: XCTestCase {
    func testInventoryMapsWholeDisksPartitionsAndVolumes() {
        let observations = [
            fixtureObservation(bsdName: "disk4", sizeBytes: 4_000_000_000_000, serial: "SN-A"),
            fixtureObject(bsdName: "disk4s1", backing: "disk4", content: "Apple_APFS"),
            fixtureObservation(
                bsdName: "disk5",
                sizeBytes: 8_000_000_000_000,
                serial: "SN-B",
                protocolName: "SATA",
                interconnect: "SATA"
            ),
            fixtureObject(bsdName: "disk6", backing: "disk4", isWhole: true, content: "Apple_APFS"),
            fixtureObject(bsdName: "disk6s1", backing: "disk4", content: "Apple_HFS"),
            fixtureObject(bsdName: "disk8", backing: nil, content: "SomeVolume"),
        ]
        let inventory = Inventory.build(from: observations)
        XCTAssertEqual(inventory.schema, "openraid.macos.identity.v1")
        XCTAssertEqual(inventory.members.map(\.bsdName), ["disk4", "disk5"])
        XCTAssertTrue(inventory.conflicts.isEmpty)
        XCTAssertEqual(
            inventory.objects.map(\.bsdName),
            ["disk4", "disk4s1", "disk5", "disk6", "disk6s1", "disk8"]
        )

        let fingerprint4 = inventory.members[0].fingerprint
        let fingerprint5 = inventory.members[1].fingerprint
        XCTAssertNotNil(fingerprint4)
        XCTAssertNotNil(fingerprint5)
        XCTAssertNotEqual(fingerprint4, fingerprint5)
        XCTAssertTrue(inventory.members.allSatisfy { $0.isImportEligible })
        XCTAssertEqual(inventory.importEligibleMembers.count, 2)

        XCTAssertEqual(inventory.object(forBSDName: "disk4s1")?.backingWholeDiskBSDName, "disk4")
        XCTAssertEqual(inventory.object(forBSDName: "disk4s1")?.memberFingerprint, fingerprint4)
        XCTAssertEqual(inventory.member(forBSDName: "disk4s1")?.bsdName, "disk4")
        XCTAssertEqual(inventory.member(forBSDName: "disk6")?.bsdName, "disk4")
        XCTAssertEqual(inventory.member(forBSDName: "disk6s1")?.bsdName, "disk4")
        XCTAssertEqual(inventory.member(forBSDName: "disk5")?.bsdName, "disk5")
        XCTAssertNil(inventory.member(forBSDName: "disk99"))
        XCTAssertNil(inventory.member(forBSDName: "disk8"))

        let resolved = inventory.resolvedMember(forBSDName: "disk4s1")
        XCTAssertEqual(resolved?.requestedBSDName, "disk4s1")
        XCTAssertEqual(resolved?.object.bsdName, "disk4s1")
        XCTAssertEqual(resolved?.member.bsdName, "disk4")
        XCTAssertEqual(inventory.uniqueMember(byFingerprint: fingerprint4!)?.bsdName, "disk4")
        XCTAssertEqual(inventory.uniqueMember(byFingerprint: fingerprint5!)?.bsdName, "disk5")
        XCTAssertEqual(inventory.members(byFingerprint: fingerprint4!).count, 1)
    }

    func testIdentityStableAcrossReEnumerationAndBusChanges() throws {
        let first = Inventory.build(from: [
            fixtureObservation(
                bsdName: "disk4",
                serial: "SN-A",
                mediaUUID: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                busPath: "IODeviceTree:/bus-a@1"
            ),
            fixtureObservation(
                bsdName: "disk5",
                sizeBytes: 8_000_000_000_000,
                serial: "SN-B",
                mediaUUID: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
                busPath: "IODeviceTree:/bus-b@2"
            ),
        ])
        let fingerprintA = try XCTUnwrap(first.member(forBSDName: "disk4")?.fingerprint)
        let fingerprintB = try XCTUnwrap(first.member(forBSDName: "disk5")?.fingerprint)

        let second = Inventory.build(from: [
            fixtureObservation(
                bsdName: "disk9",
                serial: "SN-A",
                mediaUUID: "cccccccc-cccc-cccc-cccc-cccccccccccc",
                busPath: "IODeviceTree:/bus-z@9"
            ),
            fixtureObservation(
                bsdName: "disk2",
                sizeBytes: 8_000_000_000_000,
                serial: "SN-B",
                mediaUUID: "dddddddd-dddd-dddd-dddd-dddddddddddd",
                busPath: "IODeviceTree:/bus-y@8"
            ),
            fixtureObject(bsdName: "disk9s1", backing: "disk9"),
        ])
        XCTAssertEqual(second.members.map(\.bsdName), ["disk2", "disk9"])
        XCTAssertEqual(second.uniqueMember(byFingerprint: fingerprintA)?.bsdName, "disk9")
        XCTAssertEqual(second.uniqueMember(byFingerprint: fingerprintB)?.bsdName, "disk2")
        XCTAssertEqual(second.member(forBSDName: "disk9")?.fingerprint ?? "", fingerprintA)
        XCTAssertEqual(second.member(forBSDName: "disk9s1")?.bsdName, "disk9")
        XCTAssertEqual(second.member(forBSDName: "disk9s1")?.fingerprint ?? "", fingerprintA)
        XCTAssertTrue(second.conflicts.isEmpty)
        XCTAssertTrue(second.members.allSatisfy { $0.isImportEligible })
    }

    func testUnstableDiskHasNoFingerprintAndIsNotEligible() {
        let inventory = Inventory.build(from: [
            fixtureObservation(bsdName: "disk4", serial: nil, wwn: nil, daDeviceGUID: nil),
            fixtureObject(bsdName: "disk4s1", backing: "disk4"),
        ])
        XCTAssertEqual(inventory.members.count, 1)
        let member = inventory.members[0]
        XCTAssertEqual(member.stability, .unstableNoHardwareIdentifier)
        XCTAssertNil(member.fingerprint)
        XCTAssertEqual(member.resolution, .unique)
        XCTAssertFalse(member.isImportEligible)
        XCTAssertTrue(inventory.importEligibleMembers.isEmpty)
        XCTAssertNil(inventory.object(forBSDName: "disk4s1")?.memberFingerprint)
        XCTAssertNil(inventory.member(forBSDName: "disk4s1")?.fingerprint)
        XCTAssertEqual(inventory.member(forBSDName: "disk4s1")?.bsdName, "disk4")
    }

    func testDuplicateFingerprintAndSerialAreConflicts() {
        let inventory = Inventory.build(from: [
            fixtureObservation(bsdName: "disk4", serial: "SN-DUP"),
            fixtureObservation(bsdName: "disk5", serial: "SN-DUP"),
        ])
        XCTAssertEqual(inventory.members.count, 2)
        XCTAssertTrue(inventory.members.allSatisfy {
            $0.resolution == .conflict && !$0.isImportEligible
        })
        let fingerprint = inventory.members[0].fingerprint
        XCTAssertNotNil(fingerprint)
        XCTAssertEqual(inventory.members(byFingerprint: fingerprint!).count, 2)
        XCTAssertNil(inventory.uniqueMember(byFingerprint: fingerprint!))
        let kinds = Set(inventory.conflicts.map(\.kind))
        XCTAssertTrue(kinds.contains("fingerprint"))
        XCTAssertTrue(kinds.contains("serial"))
        XCTAssertTrue(inventory.importEligibleMembers.isEmpty)
    }

    func testSameSerialDifferentCapacityIsConflictWithoutSharedFingerprint() {
        let inventory = Inventory.build(from: [
            fixtureObservation(bsdName: "disk4", sizeBytes: 4_000_000_000_000, serial: "SN-SAME"),
            fixtureObservation(bsdName: "disk5", sizeBytes: 8_000_000_000_000, serial: "SN-SAME"),
        ])
        XCTAssertNotEqual(inventory.members[0].fingerprint, inventory.members[1].fingerprint)
        XCTAssertTrue(inventory.members.allSatisfy {
            $0.resolution == .conflict && !$0.isImportEligible
        })
        XCTAssertFalse(inventory.conflicts.contains { $0.kind == "fingerprint" })
        let serialConflict = inventory.conflicts.first { $0.kind == "serial" }
        XCTAssertEqual(serialConflict?.value, "SN-SAME")
        XCTAssertEqual(serialConflict?.bsdNames, ["disk4", "disk5"])
    }

    func testSynthesizedWholeDiskIsNotAMember() {
        let inventory = Inventory.build(from: [
            fixtureObservation(
                bsdName: "disk0",
                serial: "SN-INTERNAL",
                protocolName: "Apple Fabric",
                interconnect: "Apple Fabric",
                location: "Internal"
            ),
            fixtureObject(bsdName: "disk3", backing: "disk0", isWhole: true, content: "Apple_APFS"),
            fixtureObject(bsdName: "disk3s1", backing: "disk0", content: "Apple_APFS"),
        ])
        XCTAssertEqual(inventory.members.map(\.bsdName), ["disk0"])
        XCTAssertEqual(inventory.member(forBSDName: "disk3")?.bsdName, "disk0")
        XCTAssertEqual(inventory.member(forBSDName: "disk3s1")?.bsdName, "disk0")
        XCTAssertEqual(inventory.object(forBSDName: "disk3")?.isWhole, true)
        XCTAssertEqual(inventory.object(forBSDName: "disk3")?.memberFingerprint, inventory.members[0].fingerprint)
    }

    func testUnmappedObjectIsNotResolved() {
        let inventory = Inventory.build(from: [
            fixtureObject(bsdName: "disk8", backing: nil, content: "SomeVolume"),
        ])
        XCTAssertTrue(inventory.members.isEmpty)
        XCTAssertEqual(inventory.objects.count, 1)
        XCTAssertNil(inventory.objects[0].backingWholeDiskBSDName)
        XCTAssertNil(inventory.resolvedMember(forBSDName: "disk8"))
        XCTAssertNil(inventory.object(forBSDName: "disk99"))
        XCTAssertNil(inventory.member(forBSDName: "disk99"))
    }

    func testInventoryJSONRoundTripAndSchemaKeys() throws {
        let inventory = Inventory.build(from: [
            fixtureObservation(bsdName: "disk4", serial: "SN-A", wwn: "0x5000-0000-0000-0001"),
            fixtureObject(bsdName: "disk4s1", backing: "disk4"),
        ])
        let data = try identityJSONEncoder().encode(inventory)
        let object = try XCTUnwrap(
            JSONSerialization.jsonObject(with: data) as? [String: Any]
        )
        XCTAssertEqual(object["schema"] as? String, "openraid.macos.identity.v1")
        let members = try XCTUnwrap(object["members"] as? [[String: Any]])
        let member = try XCTUnwrap(members.first)
        XCTAssertEqual(member["bsd_name"] as? String, "disk4")
        XCTAssertEqual(member["resolution"] as? String, "unique")
        XCTAssertNotNil(member["fingerprint"] as? String)
        let identity = try XCTUnwrap(member["identity"] as? [String: Any])
        XCTAssertEqual(identity["serial"] as? String, "SN-A")
        XCTAssertEqual(identity["wwn"] as? String, "5000000000000001")
        XCTAssertEqual((identity["capacity_bytes"] as? NSNumber)?.uint64Value, 4_000_000_000_000)
        let interface = try XCTUnwrap(identity["interface"] as? [String: Any])
        XCTAssertEqual(interface["protocol"] as? String, "USB")
        XCTAssertEqual(interface["is_internal"] as? Bool, false)

        let decoded = try identityJSONDecoder().decode(Inventory.self, from: data)
        XCTAssertEqual(decoded, inventory)
    }
}
