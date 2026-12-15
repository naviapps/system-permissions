import AppKit
import Foundation
import SystemPermissions

extension PermissionEnvironment {
  /// Live implementation backed by system frameworks.
  /// Rust admits each operation before it reaches these providers.
  static let live = PermissionEnvironment(
    platform: .macOS,
    nativeAccess: { type, options, request in
      switch type {
      case .accessibility, .automation, .inputMonitoring, .screenRecording:
        return macosAccess(type, options: options, request: request)
      case .camera, .microphone, .contacts, .calendars, .reminders, .photos, .speechRecognition:
        if request {
          return await NativePermissions.macosAccessAsync(type, options: options, request: true)
        }
        return macosAccess(type, options: options, request: false)
      case .notifications:
        return await NativePermissions.macosAccessAsync(type, options: options, request: request)
      case .eventPosting:
        if request {
          return await MainActor.run {
            eventPostingAccess(
              preflight: { macosAccess(type, options: options, request: false) },
              request: { macosAccess(type, options: options, request: true) })
          }
        }
        return macosAccess(type, options: options, request: false)
      default:
        return nil
      }
    },
    status: { type, _ in .unsupported(type.capability) },
    requestAccess: { type, _ in .unsupported(type.capability) },
    openURL: { url in
      if url.absoluteString
        == "x-apple.systempreferences:\(PermissionChecker.systemSettingsAppIdentifier)"
      {
        return PermissionChecker.openSystemSettingsApp() == .supported(true)
      }
      return NSWorkspace.shared.open(url)
    }
  )
}

func eventPostingAccess(
  preflight: () -> PermissionOperationResult<PermissionStatus>,
  request: () -> PermissionOperationResult<PermissionStatus>
) -> PermissionOperationResult<PermissionStatus> {
  guard !Task.isCancelled else { return .supported(.unknown) }
  let observation = preflight()
  guard !Task.isCancelled else { return .supported(.unknown) }
  guard observation == .supported(.denied) else { return observation }
  let result = request()
  guard !Task.isCancelled else { return .supported(.unknown) }
  return result
}

private func macosAccess(_ type: PermissionType, options: PermissionOptions?, request: Bool)
  -> PermissionOperationResult<PermissionStatus>
{
  guard !Task.isCancelled else { return .supported(.unknown) }
  var input: [String: any Encodable] = [
    "op": "macosAccess", "permission": type.descriptor, "request": request,
  ]
  if let options { input["options"] = options }
  do {
    return try NativePermissions.call(input)
  } catch let failure as NativePermissions.Failure
    where failure.code == "invalidTargetApplication" || failure.code == "inputTooLarge"
  {
    return .failed(.invalidOptions)
  } catch {
    return .failed(.apiUnavailable)
  }
}
