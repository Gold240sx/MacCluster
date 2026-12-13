// swift-tools-version:5.9
// MacCluster Studio: the SwiftUI front end. All cluster logic lives in the
// Rust `mc` / `mc-agent` binaries, which the app bundles and talks to over
// JSON. Build the .app with `apps/studio/build.sh`.
import PackageDescription

let package = Package(
    name: "MacClusterStudio",
    platforms: [.macOS(.v14)],
    targets: [
        // Models, the `mc` bridge and worker setup. Foundation only, so it
        // can be unit tested without a UI.
        .target(name: "StudioCore", path: "Sources/StudioCore"),
        .executableTarget(
            name: "MacClusterStudio",
            dependencies: ["StudioCore"],
            path: "Sources/MacClusterStudio"
        ),
        .testTarget(
            name: "StudioCoreTests",
            dependencies: ["StudioCore"],
            path: "Tests/StudioCoreTests"
        ),
    ]
)
