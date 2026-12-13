extension PermissionType {
  /// Built-in permission types in display order.
  public static let builtIn: [PermissionType] = {
    guard
      let descriptors = try? NativePermissions.call(
        ["op": "builtIns"], as: [PermissionDescriptor].self)
    else { return [] }
    return descriptors.compactMap { builtInByIdentifier[$0.id] }
  }()

  /// Stable package identifier for this permission type.
  public var id: String {
    switch self {
    case .automation(let target): return "automation:" + target
    case .custom(let custom): return custom.identifier
    default:
      guard let identifier = Self.builtInIdentifiers[self] else {
        preconditionFailure("A built-in permission requires a wire identifier.")
      }
      return identifier
    }
  }

  // Rust owns the built-in list and display order. This table projects its
  // identifiers into the public Swift cases in both directions.
  private static let builtInIdentifiers: [PermissionType: String] = [
    .accessibility: "accessibility",
    .inputMonitoring: "input_monitoring",
    .screenRecording: "screen_recording",
    .camera: "camera",
    .microphone: "microphone",
    .contacts: "contacts",
    .calendars: "calendars",
    .reminders: "reminders",
    .photos: "photos",
    .speechRecognition: "speech_recognition",
    .notifications: "notifications",
    .location: "location",
    .bluetooth: "bluetooth",
    .localNetwork: "local_network",
    .mediaLibrary: "media_library",
    .systemAudioCapture: "system_audio_capture",
    .desktopFolder: "desktop_folder",
    .documentsFolder: "documents_folder",
    .downloadsFolder: "downloads_folder",
    .networkVolumes: "network_volumes",
    .removableVolumes: "removable_volumes",
    .fileProviderDomain: "file_provider_domain",
    .fullDiskAccess: "full_disk_access",
    .eventPosting: "event_posting",
  ]
  static let builtInByIdentifier = Dictionary(
    uniqueKeysWithValues: builtInIdentifiers.map { ($0.value, $0.key) })
}
