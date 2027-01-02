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
import Dispatch
import OpenRAIDStorageHelperCore
import COpenRAIDAsync

setbuf(stdout, nil)

let helperVersion = "0.2.0"
let dextClass = "IOUserSCSIParallelInterfaceController"
let dextServiceName = "OpenRAIDVirtualDisk"
let dextBundleIdentifier = "com.adamgreenwell.openraid.VirtualDisk"
let statKeys = ["Tasks", "Reads", "Writes", "ReadBytes", "WriteBytes", "ZeroReads", "ZeroWrites", "LastOpcode"]

func usage() {
    print("""
    usage: openraid-storage-helper [probe|serve [--service-name <name>]|version]
      probe    match the OpenRAID dext in the IORegistry and print read-only status
      serve    run the supervised user-client service loop (optional service-name override for development)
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


func asyncPayload(_ result: OpenRAIDAsyncResult) -> [UInt8] {
    var copy = result
    var bytes: [UInt8] = []
    for index in 5..<16 {
        var word = openraid_async_arg(&copy, UInt32(index))
        for _ in 0..<8 {
            bytes.append(UInt8(word & 0xff))
            word >>= 8
        }
    }
    return Array(bytes.prefix(Int(openraid_async_arg(&copy, 4))))
}

func runAsyncChecks(connection: io_connect_t) -> Bool {
    var allPassed = true
    func report(_ name: String, _ passed: Bool, _ detail: String) {
        print("  async \(name): \(passed ? "PASS" : "FAIL") (\(detail))")
        if !passed { allPassed = false }
    }

    var normal = OpenRAIDAsyncResult()
    _ = openraid_async_read(connection, OPENRAID_ASYNC_MODE_NORMAL, 101, 1234, 1, 50, 2000, -1, &normal)
    let expected = Array(openRAIDExpectedSectorPattern(lba: 1234, blocks: 1).prefix(Int(openRAIDUserClientAsyncMaxPayloadBytes)))
    let normalOK = normal.callResult == KERN_SUCCESS && normal.completionResult == KERN_SUCCESS &&
        normal.callbackCount == 1 && normal.argCount >= 16 && openraid_async_arg(&normal, 0) == 101 &&
        openraid_async_arg(&normal, 2) == 1234 && openraid_async_arg(&normal, 3) == 1 &&
        openraid_async_arg(&normal, 4) == openRAIDUserClientAsyncMaxPayloadBytes &&
        asyncPayload(normal) == expected
    report("normal completion", normalOK, "call=0x\(String(normal.callResult, radix: 16)) completion=0x\(String(normal.completionResult, radix: 16)) callbacks=\(normal.callbackCount) args=\(normal.argCount)")

    var cancelled = OpenRAIDAsyncResult()
    _ = openraid_async_read(connection, OPENRAID_ASYNC_MODE_CANCEL, 102, 0, 1, 5000, 2000, 50, &cancelled)
    let cancelOK = cancelled.callResult == KERN_SUCCESS && cancelled.cancelResult == KERN_SUCCESS &&
        cancelled.completionResult == kIOReturnAborted && cancelled.callbackCount == 1 && openraid_async_arg(&cancelled, 0) == 102
    report("cancel", cancelOK, "cancel=0x\(String(cancelled.cancelResult, radix: 16)) completion=0x\(String(cancelled.completionResult, radix: 16)) callbacks=\(cancelled.callbackCount)")

    var timedOut = OpenRAIDAsyncResult()
    _ = openraid_async_read(connection, OPENRAID_ASYNC_MODE_TIMEOUT, 103, 0, 1, 5000, 150, 0, &timedOut)
    let timeoutOK = timedOut.callResult == KERN_SUCCESS && timedOut.timedOut == 1 &&
        timedOut.cancelResult == KERN_SUCCESS && timedOut.completionResult == kIOReturnAborted &&
        timedOut.callbackCount == 1 && openraid_async_arg(&timedOut, 0) == 103
    report("timeout then cancel", timeoutOK, "timedOut=\(timedOut.timedOut) cancel=0x\(String(timedOut.cancelResult, radix: 16)) callbacks=\(timedOut.callbackCount)")

    var busy = OpenRAIDAsyncResult()
    _ = openraid_async_read(connection, OPENRAID_ASYNC_MODE_BUSY, 104, 1234, 1, 250, 2000, 0, &busy)
    let busyOK = busy.callResult == KERN_SUCCESS && busy.secondCallResult == kIOReturnBusy &&
        busy.completionResult == KERN_SUCCESS && busy.callbackCount == 1 && busy.secondCallbackCount == 0 &&
        openraid_async_arg(&busy, 0) == 104
    report("busy rejection", busyOK, "second=0x\(String(busy.secondCallResult, radix: 16)) callbacks=\(busy.callbackCount) secondCallbacks=\(busy.secondCallbackCount)")

    report("exactly-once delivery", normal.callbackCount == 1 && cancelled.callbackCount == 1 && timedOut.callbackCount == 1 && busy.callbackCount == 1,
           "callbacks normal=\(normal.callbackCount) cancel=\(cancelled.callbackCount) timeout=\(timedOut.callbackCount) busy=\(busy.callbackCount)")
    return allPassed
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
    var asyncFailed = false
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
                        if !runAsyncChecks(connection: connection) {
                            asyncFailed = true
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
    if asyncFailed {
        print("FAIL: async user-client checks failed")
        return 1
    }
    print("PASS: read-only dext discovery succeeded (\(count) service(s))")
    return 0
}

final class StopFlag {
    private let lock = NSLock()
    private var requested = false

    func request() {
        lock.lock()
        requested = true
        lock.unlock()
    }

    var isSet: Bool {
        lock.lock()
        defer { lock.unlock() }
        return requested
    }
}

final class HelperServiceRunner {
    private let serviceName: String
    private let pollInterval: TimeInterval
    private let reconnectPolicy: ReconnectPolicy
    private let stop: StopFlag

    private var connection: io_connect_t = 0
    private var connected = false
    private var reconnectAttempt = 0
    private var timer: Timer?
    private var connections = 0
    private var checks = 0
    private var failures = 0

    init(serviceName: String,
         pollInterval: TimeInterval = 1.0,
         reconnectPolicy: ReconnectPolicy = ReconnectPolicy(),
         stop: StopFlag) {
        self.serviceName = serviceName
        self.pollInterval = pollInterval
        self.reconnectPolicy = reconnectPolicy
        self.stop = stop
    }

    func run() -> Int32 {
        log("starting (poll=\(String(format: "%.2f", pollInterval))s)")
        schedule(after: 0)
        CFRunLoopRun()
        timer?.invalidate()
        timer = nil
        closeConnection()
        log("stopped (connections=\(connections), checks=\(checks), failures=\(failures))")
        return 0
    }

    private func log(_ message: String) {
        print("serve: \(message)")
    }

    private func schedule(after delay: TimeInterval) {
        timer?.invalidate()
        let next = Timer(timeInterval: max(delay, 0.001), repeats: false) { [weak self] _ in
            self?.tick()
        }
        timer = next
        RunLoop.main.add(next, forMode: .default)
    }

    private func scheduleReconnect() {
        let delay = reconnectPolicy.delay(forAttempt: reconnectAttempt)
        reconnectAttempt += 1
        log("dext unavailable; retry in \(String(format: "%.2f", delay))s")
        schedule(after: delay)
    }

    private func tick() {
        if stop.isSet {
            CFRunLoopStop(CFRunLoopGetMain())
            return
        }
        if connected {
            if checkHealth() {
                checks += 1
                schedule(after: pollInterval)
            } else {
                failures += 1
                log("dext connection lost; reconnecting")
                closeConnection()
                scheduleReconnect()
            }
        } else if tryConnect() {
            schedule(after: pollInterval)
        } else {
            scheduleReconnect()
        }
    }

    private func findService() -> io_service_t? {
        guard let matching = IOServiceNameMatching(serviceName) else { return nil }
        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iterator) == KERN_SUCCESS else {
            return nil
        }
        defer { IOObjectRelease(iterator) }
        let service = IOIteratorNext(iterator)
        return service != 0 ? service : nil
    }

    private func tryConnect() -> Bool {
        guard let service = findService() else { return false }
        defer { IOObjectRelease(service) }

        var candidate: io_connect_t = 0
        let openResult = IOServiceOpen(service, mach_task_self_, 0, &candidate)
        guard openResult == KERN_SUCCESS else {
            log("user-client open failed (0x\(String(openResult, radix: 16)))")
            return false
        }

        var status = OpenRAIDUserClientStatus()
        var statusSize = MemoryLayout<OpenRAIDUserClientStatus>.size
        let statusResult = IOConnectCallStructMethod(candidate, openRAIDUserClientSelectorGetStatus,
                                                     nil, 0, &status, &statusSize)
        let problems = validateOpenRAIDUserClientStatus(status)
        guard statusResult == KERN_SUCCESS,
              statusSize >= MemoryLayout<OpenRAIDUserClientStatus>.size,
              problems.isEmpty else {
            log("user-client status check failed (0x\(String(statusResult, radix: 16)), size=\(statusSize))")
            IOServiceClose(candidate)
            return false
        }

        connection = candidate
        connected = true
        reconnectAttempt = 0
        connections += 1
        log("connected: version=\(status.version) capacityBytes=\(status.capacityBytes) blockSize=\(status.blockSize) readOnly=\((status.flags & openRAIDUserClientFlagReadOnly) != 0)")
        return true
    }

    private func checkHealth() -> Bool {
        guard connection != 0 else { return false }
        var status = OpenRAIDUserClientStatus()
        var statusSize = MemoryLayout<OpenRAIDUserClientStatus>.size
        let result = IOConnectCallStructMethod(connection, openRAIDUserClientSelectorGetStatus,
                                               nil, 0, &status, &statusSize)
        return result == KERN_SUCCESS
            && statusSize >= MemoryLayout<OpenRAIDUserClientStatus>.size
            && validateOpenRAIDUserClientStatus(status).isEmpty
    }

    private func closeConnection() {
        if connection != 0 {
            IOServiceClose(connection)
            connection = 0
        }
        connected = false
    }
}

func serve(serviceName: String = dextServiceName) -> Int32 {
    let stop = StopFlag()
    _ = signal(SIGINT, SIG_IGN)
    _ = signal(SIGTERM, SIG_IGN)
    let signalQueue = DispatchQueue(label: "com.adamgreenwell.openraid.storage-helper.signals")
    var signalSources: [DispatchSourceSignal] = []
    for sig in [SIGINT, SIGTERM] {
        let source = DispatchSource.makeSignalSource(signal: sig, queue: signalQueue)
        source.setEventHandler {
            stop.request()
            CFRunLoopStop(CFRunLoopGetMain())
        }
        source.resume()
        signalSources.append(source)
    }

    let runner = HelperServiceRunner(serviceName: serviceName, stop: stop)
    let result = runner.run()
    for source in signalSources {
        source.cancel()
    }
    return result
}

let arguments = Array(CommandLine.arguments.dropFirst())
let command = arguments.first ?? "probe"
switch command {
case "probe":
    exit(probe())
case "serve":
    var serviceName = dextServiceName
    if let flag = arguments.firstIndex(of: "--service-name"), flag + 1 < arguments.count {
        serviceName = arguments[flag + 1]
    }
    exit(serve(serviceName: serviceName))
case "version", "--version":
    print(helperVersion)
    exit(0)
default:
    usage()
    exit(64)
}
