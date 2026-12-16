// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Qenlo",
    platforms: [.macOS(.v13), .iOS(.v16)],
    products: [.library(name: "Qenlo", targets: ["Qenlo"])],
    targets: [
        .binaryTarget(name: "CQenlo", path: "CQenlo.xcframework"),
        .target(
            name: "Qenlo",
            dependencies: ["CQenlo"],
            linkerSettings: [
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                .linkedFramework("Metal", .when(platforms: [.macOS])),
                .linkedFramework("QuartzCore", .when(platforms: [.macOS])),
                .linkedFramework("AppKit", .when(platforms: [.macOS])),
                .linkedLibrary("c++")
            ]
        ),
        .testTarget(name: "QenloTests", dependencies: ["Qenlo"]),
    ]
)
