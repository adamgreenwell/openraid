import XCTest
import OpenRAIDIdentity

final class IdentityTests: XCTestCase {
    func testStableIdentityFromSerialCapacityAndInterface() {
        let identity = IdentityMapper.identity(from: fixtureObservation())
        XCTAssertEqual(identity.serial, "SN-AAA-001")
        XCTAssertNil(identity.wwn)
        XCTAssertEqual(identity.capacityBytes, 4_000_000_000_000)
        XCTAssertEqual(identity.interface.protocolName, "USB")
        XCTAssertEqual(identity.interface.interconnect, "USB")
        XCTAssertEqual(identity.interface.location, "External")
        XCTAssertEqual(identity.interface.isInternal, false)
        XCTAssertEqual(identity.interface.isRemovable, false)
        XCTAssertEqual(identity.interface.isSolidState, false)
        XCTAssertEqual(identity.model, "Acme Disk 4000")
        XCTAssertEqual(identity.revision, "1.0")
        XCTAssertEqual(identity.stability, .stable)
        XCTAssertEqual(identity.fingerprint?.count, 32)
        XCTAssertEqual(identity.fingerprintHex?.count, 64)
        XCTAssertTrue(identity.fingerprintHex?.allSatisfy { $0.isHexDigit } ?? false)
    }

    func testFingerprintStableAcrossBSDNamePathsAndUUIDs() {
        let original = IdentityMapper.identity(from: fixtureObservation(bsdName: "disk4"))
        let reenumerated = IdentityMapper.identity(
            from: fixtureObservation(
                bsdName: "disk12",
                mediaUUID: "22222222-2222-2222-2222-222222222222",
                busName: "DifferentBus",
                busPath: "IODeviceTree:/other-bus@9",
                devicePath: "IOService:/different/device@7",
                appearanceTime: 9_999.0
            )
        )
        XCTAssertEqual(original, reenumerated)
        XCTAssertEqual(original.fingerprintHex, reenumerated.fingerprintHex)
        XCTAssertNotNil(original.fingerprintHex)

        // The same hardware behind a different bus and after a bus renumbering
        // derives the same identity; the BSD name and paths are not in the
        // fingerprint material.
        let material = IdentityFingerprint.material(for: original)
        let materialText = String(decoding: material, as: UTF8.self)
        XCTAssertFalse(materialText.contains("disk4"))
        XCTAssertFalse(materialText.contains("apple-bus"))
        XCTAssertFalse(materialText.contains("11111111"))
    }

    func testFingerprintChangesForSerialCapacityOrInterface() {
        let baseline = IdentityMapper.identity(from: fixtureObservation())
        let baselineFingerprint = baseline.fingerprintHex
        XCTAssertNotNil(baselineFingerprint)

        let cases: [(String, DeviceIdentity)] = [
            ("serial", IdentityMapper.identity(from: fixtureObservation(serial: "SN-AAA-002"))),
            (
                "capacity",
                IdentityMapper.identity(from: fixtureObservation(sizeBytes: 4_000_000_000_512))
            ),
            (
                "protocol",
                IdentityMapper.identity(
                    from: fixtureObservation(protocolName: "SATA", interconnect: "USB")
                )
            ),
            (
                "interconnect",
                IdentityMapper.identity(
                    from: fixtureObservation(protocolName: "USB", interconnect: "PCI")
                )
            ),
            (
                "location",
                IdentityMapper.identity(from: fixtureObservation(location: "Internal"))
            ),
        ]
        for (label, identity) in cases {
            XCTAssertNotEqual(
                identity.fingerprintHex,
                baselineFingerprint,
                "\(label) must affect the fingerprint"
            )
        }

        // Informational values and block size are not fingerprint material.
        let informational = IdentityMapper.identity(
            from: fixtureObservation(
                sizeBytes: 4_000_000_000_000,
                blockSizeBytes: 4096,
                product: "Other Model",
                revision: "9.9",
                mediumType: "Solid State"
            )
        )
        XCTAssertEqual(informational.fingerprintHex, baselineFingerprint)
    }

    func testMissingHardwareIdentifierIsUnstableWithoutFingerprint() {
        let identity = IdentityMapper.identity(from: fixtureObservation(serial: nil, wwn: nil))
        XCTAssertEqual(identity.stability, .unstableNoHardwareIdentifier)
        XCTAssertNil(identity.fingerprint)
        XCTAssertNil(identity.fingerprintHex)
        XCTAssertEqual(identity.capacityBytes, 4_000_000_000_000)
    }

    func testWWNAloneIsStableAndNormalized() {
        let identity = IdentityMapper.identity(
            from: fixtureObservation(
                serial: nil,
                wwn: "0x5000-0000-0000-0001",
                daDeviceGUID: nil
            )
        )
        XCTAssertEqual(identity.wwn, "5000000000000001")
        XCTAssertEqual(identity.stability, .stable)
        XCTAssertNotNil(identity.fingerprintHex)

        let fromDeviceGUID = IdentityMapper.identity(
            from: fixtureObservation(
                serial: nil,
                wwn: nil,
                daDeviceGUID: "5000:0000:0000:0002"
            )
        )
        XCTAssertEqual(fromDeviceGUID.wwn, "5000000000000002")
        XCTAssertEqual(fromDeviceGUID.stability, .stable)

        let invalid = IdentityMapper.identity(
            from: fixtureObservation(serial: nil, wwn: "not-a-wwn", daDeviceGUID: nil)
        )
        XCTAssertNil(invalid.wwn)
        XCTAssertEqual(invalid.stability, .unstableNoHardwareIdentifier)
        XCTAssertNil(invalid.fingerprint)
    }

    func testZeroCapacityIsUnstable() {
        let identity = IdentityMapper.identity(
            from: fixtureObservation(sizeBytes: 0, daMediaSize: 0)
        )
        XCTAssertEqual(identity.capacityBytes, 0)
        XCTAssertEqual(identity.stability, .unstableInvalidCapacity)
        XCTAssertNil(identity.fingerprint)
        XCTAssertNil(identity.fingerprintHex)
    }

    func testDiskArbitrationFallbackFillsInterfaceAndCapacity() {
        let observation = DeviceObservation(
            bsdName: "disk7",
            isWhole: true,
            isPhysicalWhole: true,
            sizeBytes: 0,
            blockSizeBytes: nil,
            content: "GUID_partition_scheme",
            backingWholeDiskBSDName: "disk7",
            isRemovable: true,
            isEjectable: false,
            deviceCharacteristics: DeviceCharacteristics(serialNumber: "SN-ONLY"),
            protocolCharacteristics: nil,
            diskArbitration: DiskArbitrationDescription(
                mediaSize: 123_456_789,
                mediaBlockSize: 4096,
                mediaWhole: true,
                mediaContent: "GUID_partition_scheme",
                mediaName: "Fallback Media",
                mediaUUID: nil,
                volumeUUID: nil,
                deviceProtocol: "PCI-Express",
                deviceModel: "Model From DA",
                deviceRevision: "2.0",
                deviceInternal: true,
                deviceGUID: nil,
                mediaRemovable: false,
                mediaEjectable: false,
                busName: "Bus",
                busPath: "Path",
                devicePath: "DevicePath",
                appearanceTime: 1.0
            )
        )
        let identity = IdentityMapper.identity(from: observation)
        XCTAssertEqual(identity.serial, "SN-ONLY")
        XCTAssertEqual(identity.capacityBytes, 123_456_789)
        XCTAssertEqual(identity.blockSizeBytes, 4096)
        XCTAssertEqual(identity.interface.protocolName, "PCI-Express")
        XCTAssertEqual(identity.interface.interconnect, "PCI-Express")
        XCTAssertEqual(identity.interface.location, "Internal")
        XCTAssertEqual(identity.interface.isInternal, true)
        XCTAssertEqual(identity.interface.isRemovable, false)
        XCTAssertEqual(identity.model, "Model From DA")
        XCTAssertEqual(identity.revision, "2.0")
        XCTAssertEqual(identity.stability, .stable)
        XCTAssertNotNil(identity.fingerprintHex)
    }

    func testNormalizationStripsControlCharactersAndBoundsValues() {
        XCTAssertEqual(IdentityNormalizer.cleanText("  ab\nc\u{0}  "), "abc")
        XCTAssertNil(IdentityNormalizer.cleanText(" \n\t "))
        XCTAssertNil(IdentityNormalizer.cleanText(nil))
        XCTAssertEqual(IdentityNormalizer.cleanText(String(repeating: "x", count: 300))?.count, 256)

        XCTAssertEqual(
            IdentityNormalizer.normalizeWWN("0x5000-0000:0000 0001"),
            "5000000000000001"
        )
        XCTAssertEqual(
            IdentityNormalizer.normalizeWWN("500000000000000A"),
            "500000000000000a"
        )
        XCTAssertNil(IdentityNormalizer.normalizeWWN("short"))
        XCTAssertNil(IdentityNormalizer.normalizeWWN("not-hex-at-all"))
        XCTAssertNil(IdentityNormalizer.normalizeWWN(nil))

        // Serial display keeps case; the fingerprint treats it case-insensitively.
        let lower = IdentityMapper.identity(from: fixtureObservation(serial: "sn-abc"))
        let upper = IdentityMapper.identity(from: fixtureObservation(serial: "SN-ABC"))
        XCTAssertEqual(lower.serial, "sn-abc")
        XCTAssertEqual(upper.serial, "SN-ABC")
        XCTAssertEqual(lower.fingerprintHex, upper.fingerprintHex)
    }

    func testFingerprintMaterialCanonicalEncoding() {
        let identity = DeviceIdentity(
            serial: "ABC123",
            wwn: nil,
            capacityBytes: 1000,
            interface: InterfaceIdentity(
                protocolName: "USB",
                interconnect: "USB",
                location: "External"
            )
        )
        var expected = Data()
        func append(_ text: String) {
            var length = UInt32(text.utf8.count).bigEndian
            withUnsafeBytes(of: &length) { expected.append(contentsOf: $0) }
            expected.append(contentsOf: Array(text.utf8))
        }
        append("openraid.macos.identity.v1")
        append("ABC123")
        append("")
        var capacity = UInt64(1000).bigEndian
        withUnsafeBytes(of: &capacity) { expected.append(contentsOf: $0) }
        append("USB")
        append("USB")
        append("EXTERNAL")
        XCTAssertEqual(IdentityFingerprint.material(for: identity), expected)
        XCTAssertEqual(IdentityFingerprint.hex(expected), IdentityFingerprint.hex(expected))
    }

    func testFingerprintGoldenValue() {
        let identity = DeviceIdentity(
            serial: "ABC123",
            wwn: nil,
            capacityBytes: 1000,
            interface: InterfaceIdentity(
                protocolName: "USB",
                interconnect: "USB",
                location: "External"
            )
        )
        // Golden SHA-256 of the canonical material above. Update only with a
        // fingerprint version/domain change.
        XCTAssertEqual(
            identity.fingerprintHex,
            "8ad650960ec04e1c1d279d29dfd2e36a4fb04ec80637d50d2d1bcd65b6ec3d8f"
        )
    }
}
