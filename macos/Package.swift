// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "RMSTMac",
    platforms: [
        .macOS(.v13),
    ],
    products: [
        .executable(name: "RMST", targets: ["RMST"]),
    ],
    targets: [
        .target(
            name: "CRMSTCore",
            path: "Sources/CRMSTCore",
            publicHeadersPath: "include"
        ),
        .executableTarget(
            name: "RMST",
            dependencies: ["CRMSTCore"],
            path: "Sources/RMST",
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("Carbon"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("CoreMedia"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("CryptoKit"),
                .linkedFramework("ScreenCaptureKit"),
                .linkedFramework("Vision"),
            ]
        ),
    ]
)
