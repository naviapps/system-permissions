// swift-tools-version: 6.3
import PackageDescription

let frameworkRelease = "https://github.com/naviapps/system-permissions/releases/download/v0.1.0"

let nativeFramework: Target =
  if Context.environment["SDK_TOOLING_LOCAL_FRAMEWORKS"] == "1" {
    .binaryTarget(name: "CSystemPermissions", path: "Artifacts/CSystemPermissions.xcframework")
  } else {
    .binaryTarget(
      name: "CSystemPermissions",
      url: "\(frameworkRelease)/CSystemPermissions.xcframework.zip",
      checksum: "5ffc1c1755647ce07753f505f21c1c3d1a6e227093453f655497743e337a06dd")
  }

let package = Package(
  name: "SystemPermissions",
  platforms: [.macOS(.v26)],
  products: [
    .library(name: "SystemPermissions", targets: ["SystemPermissions"]),
    .library(name: "SystemPermissionsMacOS", targets: ["SystemPermissionsMacOS"]),
  ],
  targets: [
    nativeFramework,
    .target(name: "SystemPermissions", dependencies: ["CSystemPermissions"]),
    .target(name: "SystemPermissionsMacOS", dependencies: ["SystemPermissions"]),
    .testTarget(
      name: "SystemPermissionsTests", dependencies: ["SystemPermissions"],
      resources: [.copy("Fixtures/notification-options.json")]),
    .testTarget(
      name: "SystemPermissionsMacOSTests",
      dependencies: ["SystemPermissionsMacOS", "SystemPermissions"]),
  ]
)
