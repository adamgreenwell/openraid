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

    func activate() {
        status = "Activating…"
        let request = OSSystemExtensionRequest.activationRequest(
            forExtensionWithIdentifier: Self.dextIdentifier,
            queue: .main
        )
        request.delegate = self
        OSSystemExtensionManager.shared.submitRequest(request)
    }

    func deactivate() {
        status = "Removing…"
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
        status = "Approve in System Settings › Privacy & Security / Login Items & Extensions"
    }

    func request(_ request: OSSystemExtensionRequest, didFinishWithResult result: OSSystemExtensionRequest.Result) {
        switch result {
        case .completed:
            status = "Driver active"
        case .willCompleteAfterReboot:
            status = "Driver will be active after reboot"
        @unknown default:
            status = "Activation finished with result \(result.rawValue)"
        }
    }

    func request(_ request: OSSystemExtensionRequest, didFailWithError error: Error) {
        status = "Failed: \(error.localizedDescription)"
    }
}
