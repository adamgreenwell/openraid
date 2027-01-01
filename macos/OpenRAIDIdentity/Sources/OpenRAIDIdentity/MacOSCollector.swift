import CoreFoundation
import DiskArbitration
import Foundation
import IOKit
import IOKit.storage

/// Errors raised while enumerating the live macOS storage registry.
public struct MacOSCollectorError: Error, LocalizedError, Sendable {
    public let message: String

    public var errorDescription: String? {
        message
    }

    public init(_ message: String) {
        self.message = message
    }
}

/// Enumerate BSD-visible media objects from the live IOKit registry and Disk
/// Arbitration, producing point-in-time observations for ``Inventory/build(from:)``.
///
/// The collector is read-only: it opens no device nodes, issues no I/O, and
/// does not copy whole registry dictionaries into its output. It uses IOKit to
/// find the physical whole disks and their backing `Device Characteristics`
/// and `Protocol Characteristics` dictionaries, and Disk Arbitration for the
/// device/media description (protocol, model, capacity, block size, removable
/// and internal flags, and media/volume UUIDs for mapping only).
public enum MacOSCollector {
    public static func observe() throws -> [DeviceObservation] {
        guard let session = DASessionCreate(kCFAllocatorDefault) else {
            throw MacOSCollectorError("cannot create Disk Arbitration session")
        }
        guard let matching = IOServiceMatching("IOMedia") else {
            throw MacOSCollectorError("cannot create IOMedia matching dictionary")
        }
        let mutableMatching = matching as NSMutableDictionary
        var iterator: io_iterator_t = 0
        let matchResult = IOServiceGetMatchingServices(kIOMainPortDefault, mutableMatching, &iterator)
        guard matchResult == KERN_SUCCESS else {
            throw MacOSCollectorError("IOServiceGetMatchingServices failed: \(matchResult)")
        }
        defer { IOObjectRelease(iterator) }

        struct ServiceRecord {
            let service: io_registry_entry_t
            let properties: [String: Any]
            let bsdName: String
        }

        var services: [ServiceRecord] = []
        while case let service = IOIteratorNext(iterator), service != 0 {
            let properties = registryProperties(of: service)
            if let bsdName = properties["BSD Name"] as? String, !bsdName.isEmpty {
                services.append(ServiceRecord(service: service, properties: properties, bsdName: bsdName))
            } else {
                IOObjectRelease(service)
            }
        }
        defer {
            for record in services {
                IOObjectRelease(record.service)
            }
        }

        struct Analyzed {
            let record: ServiceRecord
            let ancestors: [AncestorInfo]
            let isWhole: Bool
            let isPhysicalWhole: Bool
            let deviceProperties: [String: Any]?
            let protocolProperties: [String: Any]?
        }

        var analyzed: [Analyzed] = []
        for record in services {
            let isWhole = record.properties["Whole"] as? Bool ?? false
            let ancestors = ancestors(of: record.service)
            // A whole IOMedia under another whole IOMedia is a synthesized
            // container (for example an APFS container), not a physical disk.
            let underWholeMedia = ancestors.contains { $0.isWholeMedia }
            let hasStorageAncestor = ancestors.contains { $0.isBlockStorageDevice }
            let isPhysicalWhole = isWhole && !underWholeMedia && hasStorageAncestor
            let deviceProperties = ancestors.compactMap {
                $0.properties["Device Characteristics"] as? [String: Any]
            }.first
            let protocolProperties = ancestors.compactMap {
                $0.properties["Protocol Characteristics"] as? [String: Any]
            }.first
            analyzed.append(
                Analyzed(
                    record: record,
                    ancestors: ancestors,
                    isWhole: isWhole,
                    isPhysicalWhole: isPhysicalWhole,
                    deviceProperties: deviceProperties,
                    protocolProperties: protocolProperties
                )
            )
        }

        let physicalWholeBSDNames = Set(
            analyzed.filter(\.isPhysicalWhole).map { $0.record.bsdName }
        )

        func backingWholeDisk(for item: Analyzed) -> String? {
            if item.isPhysicalWhole {
                return item.record.bsdName
            }
            for ancestor in item.ancestors {
                if ancestor.isWholeMedia,
                   let bsdName = ancestor.bsdName,
                   physicalWholeBSDNames.contains(bsdName) {
                    return bsdName
                }
            }
            return nil
        }

        var observations: [DeviceObservation] = []
        observations.reserveCapacity(analyzed.count)
        for item in analyzed {
            let properties = item.record.properties
            let size = unsignedValue(properties["Size"]) ?? 0
            let blockSize = unsignedValue(properties["Preferred Block Size"])
                ?? unsignedValue(properties["Logical Block Size"])
            let observation = DeviceObservation(
                bsdName: item.record.bsdName,
                isWhole: item.isWhole,
                isPhysicalWhole: item.isPhysicalWhole,
                sizeBytes: size,
                blockSizeBytes: blockSize,
                content: properties["Content"] as? String,
                backingWholeDiskBSDName: backingWholeDisk(for: item),
                isRemovable: properties["Removable"] as? Bool,
                isEjectable: properties["Ejectable"] as? Bool,
                deviceCharacteristics: parseDeviceCharacteristics(item.deviceProperties),
                protocolCharacteristics: parseProtocolCharacteristics(item.protocolProperties),
                diskArbitration: diskArbitrationDescription(
                    session: session,
                    bsdName: item.record.bsdName
                )
            )
            observations.append(observation)
        }

        return observations.sorted { naturalLess($0.bsdName, $1.bsdName) }
    }

    // MARK: - IOKit helpers

    private static func registryProperties(of service: io_registry_entry_t) -> [String: Any] {
        var unmanaged: Unmanaged<CFMutableDictionary>?
        let status = IORegistryEntryCreateCFProperties(
            service,
            &unmanaged,
            kCFAllocatorDefault,
            0
        )
        guard status == KERN_SUCCESS,
              let dictionary = unmanaged?.takeRetainedValue() as? [String: Any] else {
            return [:]
        }
        return dictionary
    }

    private static func ancestors(
        of service: io_registry_entry_t,
        maxDepth: Int = 32
    ) -> [AncestorInfo] {
        var result: [AncestorInfo] = []
        var current = service
        IOObjectRetain(current)
        defer { IOObjectRelease(current) }
        for _ in 0..<maxDepth {
            var parent: io_registry_entry_t = 0
            let status = IORegistryEntryGetParentEntry(current, kIOServicePlane, &parent)
            guard status == KERN_SUCCESS, parent != 0 else {
                break
            }
            IOObjectRelease(current)
            current = parent
            let properties = registryProperties(of: current)
            let ioClass = properties["IOClass"] as? String ?? ""
            let hasDeviceCharacteristics = properties["Device Characteristics"] != nil
            let hasProtocolCharacteristics = properties["Protocol Characteristics"] != nil
            result.append(
                AncestorInfo(
                    properties: properties,
                    isWholeMedia: (properties["Whole"] as? Bool) == true,
                    bsdName: properties["BSD Name"] as? String,
                    isBlockStorageDevice: ioClass == "IOBlockStorageDevice"
                        || hasDeviceCharacteristics
                        || hasProtocolCharacteristics
                )
            )
        }
        return result
    }

    private struct AncestorInfo {
        let properties: [String: Any]
        let isWholeMedia: Bool
        let bsdName: String?
        let isBlockStorageDevice: Bool
    }

    // MARK: - Characteristic parsing

    private static func parseDeviceCharacteristics(
        _ dictionary: [String: Any]?
    ) -> DeviceCharacteristics? {
        guard let dictionary else {
            return nil
        }
        return DeviceCharacteristics(
            serialNumber: stringValue(
                dictionaryValue(dictionary, names: ["Serial Number", "SerialNumber"])
            ),
            productName: stringValue(dictionaryValue(dictionary, names: ["Product Name"])),
            productRevision: stringValue(
                dictionaryValue(dictionary, names: ["Product Revision Level", "Product Revision"])
            ),
            mediumType: stringValue(dictionaryValue(dictionary, names: ["Medium Type"])),
            wwn: stringValue(
                dictionaryValue(
                    dictionary,
                    names: [
                        "WWN",
                        "World Wide Name",
                        "World Wide Identifier",
                        "NGUID",
                        "Device GUID",
                        "DeviceGUID",
                        "SAS Address",
                    ]
                )
            )
        )
    }

    private static func parseProtocolCharacteristics(
        _ dictionary: [String: Any]?
    ) -> ProtocolCharacteristics? {
        guard let dictionary else {
            return nil
        }
        return ProtocolCharacteristics(
            physicalInterconnect: stringValue(
                dictionaryValue(
                    dictionary,
                    names: ["Physical Interconnect", "Physical Interconnect Type"]
                )
            ),
            physicalInterconnectLocation: stringValue(
                dictionaryValue(
                    dictionary,
                    names: ["Physical Interconnect Location"]
                )
            ),
            sasAddress: stringValue(
                dictionaryValue(dictionary, names: ["SAS Address", "SASAddress"])
            )
        )
    }

    private static func dictionaryValue(
        _ dictionary: [String: Any],
        names: [String]
    ) -> Any? {
        let wanted = Set(names.map { $0.lowercased() })
        for (key, value) in dictionary where wanted.contains(key.lowercased()) {
            return value
        }
        return nil
    }

    private static func stringValue(_ value: Any?) -> String? {
        guard let value else {
            return nil
        }
        if let string = value as? String {
            return string
        }
        if let data = value as? Data {
            return data.map { String(format: "%02x", $0) }.joined()
        }
        if let number = value as? NSNumber {
            return number.stringValue
        }
        return nil
    }

    private static func unsignedValue(_ value: Any?) -> UInt64? {
        guard let value else {
            return nil
        }
        if let number = value as? NSNumber {
            return number.uint64Value
        }
        if let number = value as? UInt64 {
            return number
        }
        return nil
    }

    private static func booleanValue(_ value: Any?) -> Bool? {
        guard let value else {
            return nil
        }
        if let flag = value as? Bool {
            return flag
        }
        if let number = value as? NSNumber {
            return number.boolValue
        }
        return nil
    }

    // MARK: - Disk Arbitration helpers

    private static func diskArbitrationDescription(
        session: DASession,
        bsdName: String
    ) -> DiskArbitrationDescription? {
        guard let disk = DADiskCreateFromBSDName(kCFAllocatorDefault, session, bsdName) else {
            return nil
        }
        guard let raw = DADiskCopyDescription(disk) as? [String: Any] else {
            return nil
        }
        func value(_ key: CFString) -> Any? {
            raw[key as String]
        }
        func string(_ key: CFString) -> String? {
            stringValue(value(key))
        }
        func uuidString(_ key: CFString) -> String? {
            guard let rawValue = value(key) else {
                return nil
            }
            if let text = rawValue as? String {
                return text
            }
            let cfValue = rawValue as CFTypeRef
            if CFGetTypeID(cfValue) == CFUUIDGetTypeID() {
                let uuid = unsafeBitCast(rawValue as AnyObject, to: CFUUID.self)
                if let text = CFUUIDCreateString(kCFAllocatorDefault, uuid) as String? {
                    return text
                }
            }
            if CFGetTypeID(cfValue) == CFDataGetTypeID(), let data = rawValue as? Data {
                return data.map { String(format: "%02x", $0) }.joined()
            }
            return nil
        }

        return DiskArbitrationDescription(
            mediaSize: unsignedValue(value(kDADiskDescriptionMediaSizeKey)),
            mediaBlockSize: unsignedValue(value(kDADiskDescriptionMediaBlockSizeKey)),
            mediaWhole: booleanValue(value(kDADiskDescriptionMediaWholeKey)),
            mediaContent: string(kDADiskDescriptionMediaContentKey),
            mediaName: string(kDADiskDescriptionMediaNameKey),
            mediaUUID: uuidString(kDADiskDescriptionMediaUUIDKey),
            volumeUUID: uuidString(kDADiskDescriptionVolumeUUIDKey),
            deviceProtocol: string(kDADiskDescriptionDeviceProtocolKey),
            deviceModel: string(kDADiskDescriptionDeviceModelKey),
            deviceRevision: string(kDADiskDescriptionDeviceRevisionKey),
            deviceInternal: booleanValue(value(kDADiskDescriptionDeviceInternalKey)),
            deviceGUID: stringValue(value(kDADiskDescriptionDeviceGUIDKey)),
            mediaRemovable: booleanValue(value(kDADiskDescriptionMediaRemovableKey)),
            mediaEjectable: booleanValue(value(kDADiskDescriptionMediaEjectableKey)),
            busName: string(kDADiskDescriptionBusNameKey),
            busPath: string(kDADiskDescriptionBusPathKey),
            devicePath: string(kDADiskDescriptionDevicePathKey),
            appearanceTime: nil
        )
    }
}
