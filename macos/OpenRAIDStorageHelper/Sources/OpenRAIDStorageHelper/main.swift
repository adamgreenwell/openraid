// OpenRAID storage helper — Phase 0 read-only discovery scaffold.
//
// v1 targets Apple Silicon M-series Macs on macOS 27.3+. The helper bundle
// identity is com.adamgreenwell.openraid.StorageHelper; its profile carries
// com.apple.developer.driverkit.userclient-access naming the OpenRAID dext.
// This scaffold currently performs read-only IOKit discovery/status probing.
// The dext user client and storage I/O path are the next implementation step.

import Foundation
import IOKit
import Darwin
import OpenRAIDStorageHelperCore

setbuf(stdout, nil)

let helperVersion = "0.1.0"
let dextClass = "IOUserSCSIParallelInterfaceController"
let dextServiceName = "OpenRAIDVirtualDisk"
let dextBundleIdentifier = "com.adamgreenwell.openraid.VirtualDisk"
let statKeys = ["Tasks", "Reads", "Writes", "ReadBytes", "WriteBytes", "ZeroReads", "ZeroWrites", "LastOpcode"]

func usage() {
    print("""
    usage: openraid-storage-helper [probe|version]
      probe    match the OpenRAID dext in the IORegistry and print read-only status
      version  print the helper version
    """)
}

func printStats(_ service: io_service_t) {
    var properties: Unmanaged<CFMutableDictionary>?
    let kr = IORegistryEntryCreateCFProperties(service, &properties, kCFAllocatorDefault, 0)
    guard kr == KERN_SUCCESS, let dict = properties?.takeRetainedValue() as? [String: Any] else {
        print("  status: unavailable (IORegistryEntryCreateCFProperties returned 0x\(String(kr, radix: 16)))")
        return
    }
    var found = false
    for key in statKeys {
        if let value = dict[key] as? NSNumber {
            print("  \(key): \(value.uint64Value)")
            found = true
        }
    }
    if !found {
        print("  status: no counter properties published yet")
    }
}

func probe() -> Int32 {
    print("OpenRAID storage helper \(helperVersion) (read-only Phase 0 scaffold)")
    print("dext bundle id: \(dextBundleIdentifier)")

    let matching = IOServiceNameMatching(dextServiceName)
    guard let matching else {
        print("FAIL: could not create IOKit matching dictionary")
        return 1
    }
    var iterator: io_iterator_t = 0
    let matchResult = IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iterator)
    guard matchResult == KERN_SUCCESS else {
        print("FAIL: IOServiceGetMatchingServices returned 0x\(String(matchResult, radix: 16))")
        return 1
    }
    defer { IOObjectRelease(iterator) }

    var count = 0
    while case let service = IOIteratorNext(iterator), service != 0 {
        count += 1
        var nameBuffer = [CChar](repeating: 0, count: 128)
        let nameResult = IORegistryEntryGetName(service, &nameBuffer)
        let serviceName = nameResult == KERN_SUCCESS ? String(cString: nameBuffer) : "(unknown)"
        print("dext service \(count): \(serviceName) [\(dextClass)]")
        printStats(service)

        var connection: io_connect_t = 0
        let openResult = IOServiceOpen(service, mach_task_self_, 0, &connection)
        if openResult == KERN_SUCCESS {
            print("  user-client: opened")
            var status = OpenRAIDUserClientStatus()
            var statusSize = MemoryLayout<OpenRAIDUserClientStatus>.size
            let callResult = IOConnectCallStructMethod(connection, openRAIDUserClientSelectorGetStatus, nil, 0, &status, &statusSize)
            if callResult == KERN_SUCCESS && statusSize >= MemoryLayout<OpenRAIDUserClientStatus>.size {
                print("  user-client status: version=\(status.version) capacityBytes=\(status.capacityBytes) blockSize=\(status.blockSize) blockCount=\(status.blockCount) flags=0x\(String(status.flags, radix: 16))")
                let problems = validateOpenRAIDUserClientStatus(status)
                if problems.isEmpty {
                    print("  user-client status: valid read-only 64 MiB geometry")
                    func readSectors(lba: UInt64, blocks: UInt64) -> [UInt8]? {
                        var readInput: [UInt64] = [lba, blocks]
                        var data = [UInt8](repeating: 0, count: Int(blocks * 512))
                        var dataSize = data.count
                        let readResult = readInput.withUnsafeBufferPointer { buffer in
                            IOConnectCallMethod(connection, openRAIDUserClientSelectorReadSector, buffer.baseAddress, 2, nil, 0, nil, nil, &data, &dataSize)
                        }
                        return (readResult == KERN_SUCCESS && dataSize == data.count) ? data : nil
                    }
                    let sector0 = readSectors(lba: 0, blocks: 1)
                    let expected0 = openRAIDExpectedSectorPattern(lba: 0, blocks: 1)
                    if sector0 == expected0 {
                        print("  user-client read: sector 0 pattern valid (512 bytes)")
                        let last = readSectors(lba: 131071, blocks: 1)
                        let expectedLast = openRAIDExpectedSectorPattern(lba: 131071, blocks: 1)
                        if last == expectedLast {
                            print("  user-client read: last sector (lba 131071) pattern valid (512 bytes)")
                        } else {
                            print("  user-client read: last sector validation failed")
                        }
                        let multi = readSectors(lba: 1234, blocks: 8)
                        let expectedMulti = openRAIDExpectedSectorPattern(lba: 1234, blocks: 8)
                        if multi == expectedMulti {
                            print("  user-client read: 8-sector read at lba 1234 pattern valid (4096 bytes)")
                        } else {
                            print("  user-client read: 8-sector validation failed")
                        }
                        var errorsRejected = true
                        for bad in [[UInt64(131071), 2], [0, 0], [0, 9]] {
                            var scratch = [UInt8](repeating: 0, count: 512)
                            var scratchSize = scratch.count
                            let badResult = bad.withUnsafeBufferPointer { buffer in
                                IOConnectCallMethod(connection, openRAIDUserClientSelectorReadSector, buffer.baseAddress, 2, nil, 0, nil, nil, &scratch, &scratchSize)
                            }
                            if badResult == KERN_SUCCESS { errorsRejected = false }
                        }
                        var targets = OpenRAIDUserClientTargetConfig()
                        var targetsSize = MemoryLayout<OpenRAIDUserClientTargetConfig>.size
                        let targetResult = IOConnectCallStructMethod(connection, openRAIDUserClientSelectorGetTargetConfig, nil, 0, &targets, &targetsSize)
                        if targetResult == KERN_SUCCESS && targetsSize >= MemoryLayout<OpenRAIDUserClientTargetConfig>.size && validateOpenRAIDTargetConfig(targets) {
                            print("  user-client discovery: \(targets.targetCount) target(s), \(targets.lunCount) LUN(s); target=\(targets.targetID) lun=\(targets.lun) capacityBytes=\(targets.capacityBytes) blockSize=\(targets.blockSize) read-only")
                        } else {
                            print("  user-client discovery: failed (0x\(String(targetResult, radix: 16)), size=\(targetsSize))")
                        }
                        var dummy = [UInt8](repeating: 0, count: 1)
                        var dummySize = dummy.count
                        let unknownResult = IOConnectCallMethod(connection, 99, nil, 0, nil, 0, nil, nil, &dummy, &dummySize)
                        if unknownResult == KERN_SUCCESS { errorsRejected = false }
                        if errorsRejected {
                            print("  user-client errors: invalid/out-of-range reads and unknown selector rejected")
                        } else {
                            print("  user-client errors: unexpected acceptance")
                        }
                    } else {
                        print("  user-client read: sector 0 validation failed")
                    }
                } else {
                    print("  user-client status: unexpected values (\(problems))")
                }
            } else {
                print("  user-client status query: failed (0x\(String(callResult, radix: 16)), size=\(statusSize))")
            }
            IOServiceClose(connection)
        } else {
            print("  user-client: unavailable (IOServiceOpen returned 0x\(String(openResult, radix: 16)))")
        }
        IOObjectRelease(service)
    }

    if count == 0 {
        print("No \(dextClass) dext service is currently loaded.")
        return 1
    }
    print("PASS: read-only dext discovery succeeded (\(count) service(s))")
    return 0
}

let arguments = Array(CommandLine.arguments.dropFirst())
let command = arguments.first ?? "probe"
switch command {
case "probe":
    exit(probe())
case "version", "--version":
    print(helperVersion)
    exit(0)
default:
    usage()
    exit(64)
}
