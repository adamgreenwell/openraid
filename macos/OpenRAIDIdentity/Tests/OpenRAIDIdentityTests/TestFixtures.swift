import Foundation
import OpenRAIDIdentity

/// Build a synthetic physical whole-disk observation. Defaults describe an
/// interchangeable external USB disk; tests override only the fields under
/// test. Volatile IOKit/Disk Arbitration locators are filled with realistic
/// values so tests can prove they do not affect the identity.
func fixtureObservation(
    bsdName: String = "disk4",
    sizeBytes: UInt64 = 4_000_000_000_000,
    blockSizeBytes: UInt64 = 512,
    serial: String? = "SN-AAA-001",
    wwn: String? = nil,
    product: String? = "Acme Disk 4000",
    revision: String? = "1.0",
    mediumType: String? = "Rotational",
    protocolName: String? = "USB",
    interconnect: String? = "USB",
    location: String? = "External",
    daMediaSize: UInt64? = nil,
    daDeviceGUID: String? = nil,
    mediaUUID: String = "11111111-1111-1111-1111-111111111111",
    busName: String = "AppleBus",
    busPath: String = "IODeviceTree:/apple-bus@0",
    devicePath: String = "IOService:/device@0",
    appearanceTime: Double = 1_000.0
) -> DeviceObservation {
    let internalFlag = location == "Internal"
    return DeviceObservation(
        bsdName: bsdName,
        isWhole: true,
        isPhysicalWhole: true,
        sizeBytes: sizeBytes,
        blockSizeBytes: blockSizeBytes,
        content: "GUID_partition_scheme",
        backingWholeDiskBSDName: bsdName,
        isRemovable: false,
        isEjectable: false,
        deviceCharacteristics: DeviceCharacteristics(
            serialNumber: serial,
            productName: product,
            productRevision: revision,
            mediumType: mediumType,
            wwn: wwn
        ),
        protocolCharacteristics: ProtocolCharacteristics(
            physicalInterconnect: interconnect,
            physicalInterconnectLocation: location,
            sasAddress: nil
        ),
        diskArbitration: DiskArbitrationDescription(
            mediaSize: daMediaSize ?? sizeBytes,
            mediaBlockSize: blockSizeBytes,
            mediaWhole: true,
            mediaContent: "GUID_partition_scheme",
            mediaName: "\(product ?? "Disk") Media",
            mediaUUID: mediaUUID,
            volumeUUID: nil,
            deviceProtocol: protocolName,
            deviceModel: product,
            deviceRevision: revision,
            deviceInternal: internalFlag,
            deviceGUID: daDeviceGUID,
            mediaRemovable: false,
            mediaEjectable: false,
            busName: busName,
            busPath: busPath,
            devicePath: devicePath,
            appearanceTime: appearanceTime
        )
    )
}

/// Build a partition, synthesized container, or volume observation backed by
/// the named physical whole disk.
func fixtureObject(
    bsdName: String,
    backing: String?,
    isWhole: Bool = false,
    content: String? = "Apple_APFS",
    sizeBytes: UInt64 = 1_000_000_000
) -> DeviceObservation {
    DeviceObservation(
        bsdName: bsdName,
        isWhole: isWhole,
        isPhysicalWhole: false,
        sizeBytes: sizeBytes,
        blockSizeBytes: 512,
        content: content,
        backingWholeDiskBSDName: backing,
        isRemovable: false,
        isEjectable: false,
        deviceCharacteristics: nil,
        protocolCharacteristics: nil,
        diskArbitration: nil
    )
}

func identityJSONEncoder() -> JSONEncoder {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    return encoder
}

func identityJSONDecoder() -> JSONDecoder {
    JSONDecoder()
}
