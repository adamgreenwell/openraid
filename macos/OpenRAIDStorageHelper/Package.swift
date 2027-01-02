// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "OpenRAIDStorageHelper",
    platforms: [.macOS(.v13)],
    products: [
        .executable(name: "openraid-storage-helper", targets: ["OpenRAIDStorageHelper"]),
    ],
    targets: [
        .target(
            name: "OpenRAIDStorageHelperCore",
            path: "Sources/OpenRAIDStorageHelperCore"
        ),
        .executableTarget(
            name: "OpenRAIDStorageHelper",
            dependencies: ["OpenRAIDStorageHelperCore"],
            path: "Sources/OpenRAIDStorageHelper"
        ),
        .testTarget(
            name: "OpenRAIDStorageHelperTests",
            dependencies: ["OpenRAIDStorageHelperCore"],
            path: "Tests/OpenRAIDStorageHelperTests"
        ),
    ]
)
