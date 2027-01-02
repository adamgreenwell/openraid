// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "OpenRAIDStorageHelper",
    platforms: [.macOS(.v13)],
    products: [
        .executable(name: "openraid-storage-helper", targets: ["OpenRAIDStorageHelper"]),
    ],
    targets: [
        .executableTarget(
            name: "OpenRAIDStorageHelper",
            path: "Sources/OpenRAIDStorageHelper"
        ),
    ]
)
