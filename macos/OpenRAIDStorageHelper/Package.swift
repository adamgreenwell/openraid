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
        .target(
            name: "COpenRAIDAsync",
            path: "Sources/COpenRAIDAsync",
            publicHeadersPath: "include",
            linkerSettings: [
                .linkedFramework("IOKit"),
                .linkedFramework("CoreFoundation"),
            ]
        ),
        .executableTarget(
            name: "OpenRAIDStorageHelper",
            dependencies: ["OpenRAIDStorageHelperCore", "COpenRAIDAsync"],
            path: "Sources/OpenRAIDStorageHelper"
        ),
        .testTarget(
            name: "OpenRAIDStorageHelperTests",
            dependencies: ["OpenRAIDStorageHelperCore"],
            path: "Tests/OpenRAIDStorageHelperTests"
        ),
    ]
)
