// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "OpenRAIDIdentity",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "OpenRAIDIdentity", targets: ["OpenRAIDIdentity"]),
        .executable(name: "openraid-identity", targets: ["openraid-identity"]),
    ],
    targets: [
        .target(name: "OpenRAIDIdentity"),
        .executableTarget(
            name: "openraid-identity",
            dependencies: ["OpenRAIDIdentity"]
        ),
        .testTarget(
            name: "OpenRAIDIdentityTests",
            dependencies: ["OpenRAIDIdentity"]
        ),
    ]
)
