import AVFoundation
import AppKit
import Contacts
import EventKit
import Foundation
import Photos
import Speech
import SystemPermissions
import UserNotifications

extension PermissionEnvironment {
  /// Live implementation backed by system frameworks.
  /// Rust admits each operation before it reaches these providers.
  static let live = PermissionEnvironment(
    platform: .macOS,
    nativeAccess: { type, options, request in
      switch type {
      case .accessibility, .automation, .inputMonitoring, .screenRecording:
        return macosAccess(type, options: options, request: request)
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
    status: { type, options in
      switch type {
      case .camera:
        return .supported(mapAVStatus(AVCaptureDevice.authorizationStatus(for: .video)))
      case .microphone:
        return .supported(mapAVStatus(AVCaptureDevice.authorizationStatus(for: .audio)))
      case .contacts:
        return .supported(mapCNStatus(CNContactStore.authorizationStatus(for: .contacts)))
      case .calendars:
        return .supported(mapEKStatus(EKEventStore.authorizationStatus(for: .event)))
      case .reminders:
        return .supported(mapEKStatus(EKEventStore.authorizationStatus(for: .reminder)))
      case .photos:
        let accessLevel = resolvedPhotoAccessLevel(options)
        return .supported(
          mapPHStatus(PHPhotoLibrary.authorizationStatus(for: accessLevel.systemValue)))
      case .speechRecognition:
        return .supported(mapSpeechStatus(SFSpeechRecognizer.authorizationStatus()))
      case .notifications:
        guard canUseUserNotificationCenter() else { return .failed(.apiUnavailable) }
        let settings = await UNUserNotificationCenter.current().notificationSettings()
        return .supported(mapNotificationStatus(settings.authorizationStatus))
      default:
        return .unsupported(type.capability)
      }
    },
    requestAccess: { type, options in
      switch type {
      case .camera:
        let granted = await AVCaptureDevice.requestAccess(for: .video)
        return .supported(granted ? .granted : .denied)
      case .microphone:
        let granted = await AVCaptureDevice.requestAccess(for: .audio)
        return .supported(granted ? .granted : .denied)
      case .contacts:
        return await requestAccess { try await CNContactStore().requestAccess(for: .contacts) }
      case .calendars:
        return await requestAccess { try await EKEventStore().requestFullAccessToEvents() }
      case .reminders:
        return await requestAccess { try await EKEventStore().requestFullAccessToReminders() }
      case .photos:
        let accessLevel = resolvedPhotoAccessLevel(options)
        let status = await PHPhotoLibrary.requestAuthorization(for: accessLevel.systemValue)
        return .supported(mapPHStatus(status))
      case .speechRecognition:
        let status = await withCheckedContinuation { continuation in
          SFSpeechRecognizer.requestAuthorization { status in
            continuation.resume(returning: status)
          }
        }
        return .supported(mapSpeechStatus(status))
      case .notifications:
        guard canUseUserNotificationCenter() else { return .failed(.apiUnavailable) }
        return await requestNotificationAccess(
          options: resolvedNotificationOptions(options),
          status: {
            await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
          },
          request: {
            try await UNUserNotificationCenter.current().requestAuthorization(options: $0)
          })
      default:
        return .unsupported(type.capability)
      }
    },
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

private func requestAccess(_ request: () async throws -> Bool)
  async -> PermissionOperationResult<PermissionStatus>
{
  do {
    let granted = try await request()
    return .supported(granted ? .granted : .denied)
  } catch {
    return .failed(.apiUnavailable)
  }
}

private func mapAVStatus(_ status: AVAuthorizationStatus) -> PermissionStatus {
  switch status {
  case .authorized:
    return .granted
  case .denied:
    return .denied
  case .restricted:
    return .restricted
  case .notDetermined:
    return .notDetermined
  @unknown default:
    return .unknown
  }
}

private func mapCNStatus(_ status: CNAuthorizationStatus) -> PermissionStatus {
  switch status {
  case .authorized:
    return .granted
  case .denied:
    return .denied
  case .restricted:
    return .restricted
  case .notDetermined:
    return .notDetermined
  @unknown default:
    return .unknown
  }
}

private func mapEKStatus(_ status: EKAuthorizationStatus) -> PermissionStatus {
  switch status {
  case .authorized, .fullAccess:
    .granted
  case .writeOnly:
    .limited
  case .denied:
    .denied
  case .restricted:
    .restricted
  case .notDetermined:
    .notDetermined
  @unknown default:
    .unknown
  }
}

private func mapPHStatus(_ status: PHAuthorizationStatus) -> PermissionStatus {
  switch status {
  case .authorized:
    .granted
  case .limited:
    .limited
  case .denied:
    .denied
  case .restricted:
    .restricted
  case .notDetermined:
    .notDetermined
  @unknown default:
    .unknown
  }
}

private func mapSpeechStatus(_ status: SFSpeechRecognizerAuthorizationStatus) -> PermissionStatus {
  switch status {
  case .authorized:
    .granted
  case .denied:
    .denied
  case .restricted:
    .restricted
  case .notDetermined:
    .notDetermined
  @unknown default:
    .unknown
  }
}

private func mapNotificationStatus(_ status: UNAuthorizationStatus) -> PermissionStatus {
  switch status {
  case .authorized: .granted
  case .provisional: .provisional
  case .ephemeral: .ephemeral
  case .denied: .denied
  case .notDetermined: .notDetermined
  @unknown default: .unknown
  }
}

func requestNotificationAccess(
  options: NotificationRequestOptions,
  status: @Sendable () async -> UNAuthorizationStatus,
  request: @Sendable (UNAuthorizationOptions) async throws -> Bool
) async -> PermissionOperationResult<PermissionStatus> {
  let current = mapNotificationStatus(await status())
  guard current != .unknown else { return .failed(.apiUnavailable) }
  guard current == .notDetermined else { return .supported(current) }
  do {
    _ = try await request(options.systemValue)
    return .supported(mapNotificationStatus(await status()))
  } catch {
    return .failed(.apiUnavailable)
  }
}

private func resolvedPhotoAccessLevel(_ options: PermissionOptions) -> PhotoAccessLevel {
  if case .photos(let level) = options {
    return level
  }
  return .default
}

private func resolvedNotificationOptions(_ options: PermissionOptions) -> NotificationRequestOptions
{
  if case .notifications(let value) = options {
    return value
  }
  return .default
}

private func canUseUserNotificationCenter(
  bundle: Bundle = .main
) -> Bool {
  guard let bundleIdentifier = bundle.bundleIdentifier else { return false }
  return !bundleIdentifier.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    && bundle.bundleURL.pathExtension == "app"
}

extension PhotoAccessLevel {
  fileprivate var systemValue: PHAccessLevel {
    switch self {
    case .readWrite:
      .readWrite
    case .addOnly:
      .addOnly
    }
  }
}

extension NotificationRequestOptions {
  fileprivate var systemValue: UNAuthorizationOptions {
    var options: UNAuthorizationOptions = []
    if contains(.alert) { options.insert(.alert) }
    if contains(.badge) { options.insert(.badge) }
    if contains(.sound) { options.insert(.sound) }
    if contains(.criticalAlert) { options.insert(.criticalAlert) }
    if contains(.provisional) { options.insert(.provisional) }
    if contains(.providesAppNotificationSettings) {
      options.insert(.providesAppNotificationSettings)
    }
    return options
  }
}
