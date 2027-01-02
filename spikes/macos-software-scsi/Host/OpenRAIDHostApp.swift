import Combine
import SwiftUI
import SystemExtensions

/// Minimal host app for the Phase 0 DriverKit spike. It activates the
/// embedded software SCSI controller extension; the extension itself creates
/// one RAM-backed LUN, so this app does not need a user client yet.
@main
struct OpenRAIDHostApp: App {
    @StateObject private var installer = ExtensionInstaller()

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 12) {
                Text("OpenRAID virtual disk — Phase 0 spike")
                    .font(.headline)
                Text(installer.status)
                HStack {
                    Button("Install Driver") { installer.activate() }
                    Button("Remove Driver") { installer.deactivate() }
                }
                Text("Once active, a 64 MiB disk appears in Disk Utility / diskutil list. Use only disposable virtual media.")
                    .font(.caption)
                    .multilineTextAlignment(.center)
            }
            .padding(24)
            .frame(minWidth: 520)
        }
    }
}

final class ExtensionInstaller: NSObject, ObservableObject, OSSystemExtensionRequestDelegate {
    static let dextIdentifier = "com.adamgreenwell.openraid.VirtualDisk"

    @Published var status = "Driver not installed"

    override init() {
        super.init()
        // This is a one-purpose spike. Request activation as soon as the app
        // starts, even when the Mac is being driven over SSH with no visible
        // window, so the only manual step is macOS approval.
        setStatus("Launching…")
        // Allow an SSH-driven test run to deactivate the extension without
        // clicking the UI (for example to clear a pending upgrade).
        if ProcessInfo.processInfo.environment["OPENRAID_DEACTIVATE"] == "1" {
            deactivate()
        } else {
            activate()
        }
    }

    private func setStatus(_ message: String) {
        status = message
        // The test Mac is often driven over SSH, so keep a status file that
        // can be read without looking at the window.
        try? message.write(toFile: "/tmp/openraid-host-status.txt", atomically: true, encoding: .utf8)
    }

    func activate() {
        setStatus("Activating…")
        let request = OSSystemExtensionRequest.activationRequest(
            forExtensionWithIdentifier: Self.dextIdentifier,
            queue: .main
        )
        request.delegate = self
        OSSystemExtensionManager.shared.submitRequest(request)
    }

    func deactivate() {
        setStatus("Removing…")
        let request = OSSystemExtensionRequest.deactivationRequest(
            forExtensionWithIdentifier: Self.dextIdentifier,
            queue: .main
        )
        request.delegate = self
        OSSystemExtensionManager.shared.submitRequest(request)
    }

    func request(
        _ request: OSSystemExtensionRequest,
        actionForReplacingExtension existing: OSSystemExtensionProperties,
        withExtension ext: OSSystemExtensionProperties
    ) -> OSSystemExtensionRequest.ReplacementAction {
        .replace
    }

    func requestNeedsUserApproval(_ request: OSSystemExtensionRequest) {
        setStatus("Approve in System Settings › General › Login Items & Extensions › Driver Extensions")
    }

    func request(_ request: OSSystemExtensionRequest, didFinishWithResult result: OSSystemExtensionRequest.Result) {
        switch result {
        case .completed:
            setStatus("Driver active")
        case .willCompleteAfterReboot:
            setStatus("Driver will be active after reboot")
        @unknown default:
            setStatus("Activation finished with result \(result.rawValue)")
        }
    }

    func request(_ request: OSSystemExtensionRequest, didFailWithError error: Error) {
        let nsError = error as NSError
        setStatus("Failed: \(nsError.localizedDescription) [\(nsError.domain) \(nsError.code)]")
    }
}
