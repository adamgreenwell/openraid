import Darwin
import Foundation
import OpenRAIDIdentity

let version = "0.1.0"

let usage = """
usage: openraid-identity <command> [options]

Commands:
  inventory [--json]           List physical whole disks and BSD object mappings
  resolve <bsd-name> [--json]  Map a BSD disk, partition, container, or volume to its member identity

Options:
  --json       Emit machine-readable JSON (schema openraid.macos.identity.v1)
  -h, --help   Show this help
  --version    Show the version

BSD names are session-local handles. A member's persistent identity is its
fingerprint, derived from serial/WWN, capacity, and interface. Devices without
a durable hardware identifier are reported as unstable and have no fingerprint.
The JSON output contains device serials and should be treated as sensitive.

Exit codes: 0 success, 1 collection/runtime error, 2 usage error, 3 object not
found or not backed by a physical whole disk.
"""

func fail(_ message: String, code: Int32) -> Never {
    FileHandle.standardError.write(Data("openraid-identity: \(message)\n".utf8))
    exit(code)
}

func encodeJSON<T: Encodable>(_ value: T) throws -> Data {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    return try encoder.encode(value)
}

func dash(_ value: String?) -> String {
    guard let value, !value.isEmpty else {
        return "-"
    }
    return value
}

func printMember(_ member: MemberRecord, prefix: String = "  ") {
    print("\(prefix)\(member.bsdName)  stability=\(member.stability.rawValue)  resolution=\(member.resolution.rawValue)  fingerprint=\(dash(member.fingerprint))")
    let identity = member.identity
    print("\(prefix)  serial=\(dash(identity.serial))  wwn=\(dash(identity.wwn))  capacity=\(identity.capacityBytes)  block-size=\(identity.blockSizeBytes.map(String.init) ?? "-")")
    print("\(prefix)  protocol=\(dash(identity.interface.protocolName))  interconnect=\(dash(identity.interface.interconnect))  location=\(dash(identity.interface.location))")
    print("\(prefix)  model=\(dash(identity.model))  revision=\(dash(identity.revision))  medium=\(dash(identity.mediumType))")
    if !member.isImportEligible {
        print("\(prefix)  note: not import-eligible")
    }
}

func printInventory(_ inventory: Inventory) {
    print("schema: \(inventory.schema)")
    print("members (\(inventory.members.count)):")
    for member in inventory.members {
        printMember(member)
    }
    print("objects (\(inventory.objects.count)):")
    for object in inventory.objects {
        let backing = dash(object.backingWholeDiskBSDName)
        let fingerprint = dash(object.memberFingerprint)
        print("  \(object.bsdName) -> \(backing)  whole=\(object.isWhole)  fingerprint=\(fingerprint)")
    }
    if inventory.conflicts.isEmpty {
        print("conflicts: none")
    } else {
        print("conflicts (\(inventory.conflicts.count)):")
        for conflict in inventory.conflicts {
            print("  kind=\(conflict.kind)  value=\(conflict.value)  disks=\(conflict.bsdNames.joined(separator: ","))")
        }
    }
}

func printResolved(_ resolved: ResolvedMember) {
    print("requested: \(resolved.requestedBSDName)")
    print("object: \(resolved.object.bsdName)  whole=\(resolved.object.isWhole)  content=\(dash(resolved.object.content))")
    print("backing member:")
    printMember(resolved.member)
}

var arguments = Array(CommandLine.arguments.dropFirst())
if arguments.isEmpty {
    fail("missing command\n\n\(usage)", code: 2)
}
if arguments == ["--version"] {
    print("openraid-identity \(version)")
    exit(0)
}
if arguments.contains("-h") || arguments.contains("--help") {
    print(usage)
    exit(0)
}

let command = arguments.removeFirst()
var json = false
var positional: [String] = []
for argument in arguments {
    switch argument {
    case "--json":
        json = true
    case "-h", "--help":
        print(usage)
        exit(0)
    case "--version":
        print("openraid-identity \(version)")
        exit(0)
    default:
        if argument.hasPrefix("-") {
            fail("unknown option: \(argument)", code: 2)
        }
        positional.append(argument)
    }
}

switch command {
case "inventory":
    if !positional.isEmpty {
        fail("inventory takes no positional arguments", code: 2)
    }
    do {
        let observations = try MacOSCollector.observe()
        let inventory = Inventory.build(from: observations)
        if json {
            let data = try encodeJSON(inventory)
            FileHandle.standardOutput.write(data)
            FileHandle.standardOutput.write(Data("\n".utf8))
        } else {
            printInventory(inventory)
        }
        exit(0)
    } catch {
        fail("inventory failed: \(error.localizedDescription)", code: 1)
    }
case "resolve":
    guard positional.count == 1 else {
        fail("resolve takes exactly one BSD name", code: 2)
    }
    let requested = positional[0]
    do {
        let observations = try MacOSCollector.observe()
        let inventory = Inventory.build(from: observations)
        guard inventory.object(forBSDName: requested) != nil else {
            fail("no BSD object named \(requested)", code: 3)
        }
        guard let resolved = inventory.resolvedMember(forBSDName: requested) else {
            fail("\(requested) is not backed by a physical whole disk", code: 3)
        }
        if json {
            let data = try encodeJSON(resolved)
            FileHandle.standardOutput.write(data)
            FileHandle.standardOutput.write(Data("\n".utf8))
        } else {
            printResolved(resolved)
        }
        exit(0)
    } catch {
        fail("resolve failed: \(error.localizedDescription)", code: 1)
    }
default:
    fail("unknown command: \(command)\n\n\(usage)", code: 2)
}
