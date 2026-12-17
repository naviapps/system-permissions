#[cfg(windows)]
fn main() {
    use permissions_core::{
        Capability, Descriptor, OperationError, Options, PermissionResult, Platform,
        SettingsAdmission, Status, admit_settings,
    };
    use system_permissions_windows::{request, status};

    let mut args = std::env::args_os().skip(1);
    let expected_package = args.next();
    assert!(
        args.next().is_none(),
        "Expected at most one package full name"
    );
    verify_identity(expected_package.as_deref());

    let camera = Descriptor::built_in("camera").unwrap();
    let capability = Capability {
        supports_status_check: true,
        supports_request: false,
        system_settings_url: Some("ms-settings:privacy-webcam".into()),
        requires_relaunch: false,
    };
    assert_eq!(
        request(&camera, &Options::None),
        PermissionResult::Unsupported {
            capability: capability.clone(),
        },
    );
    assert_eq!(
        admit_settings(&camera, Platform::Windows, None),
        Ok(SettingsAdmission::Open { capability }),
    );

    let observation = status(&camera, &Options::None);
    if expected_package.is_some() {
        assert!(
            matches!(
                observation,
                PermissionResult::Supported {
                    value: Status::Granted
                        | Status::Denied
                        | Status::Restricted
                        | Status::NotDetermined
                        | Status::Unknown,
                } | PermissionResult::Failed {
                    error: OperationError::ApiUnavailable,
                }
            ),
            "Unexpected packaged camera status {observation:?}",
        );
        println!(
            "MSIX desktop identity, unsupported direct consent, and Settings admission passed. Camera returned {observation:?}."
        );
    } else {
        assert_eq!(
            observation,
            PermissionResult::Failed {
                error: OperationError::ApiUnavailable,
            },
        );
        println!(
            "Unpackaged desktop status, unsupported direct consent, and Settings admission passed."
        );
    }
}

#[cfg(windows)]
fn verify_identity(expected: Option<&std::ffi::OsStr>) {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::{
        APPMODEL_ERROR_NO_PACKAGE, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS,
    };
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    use windows::core::PWSTR;

    let mut length = 0;
    // SAFETY: A zero-length query passes a null output buffer and a writable length.
    let result = unsafe { GetCurrentPackageFullName(&mut length, None) };
    let Some(expected) = expected else {
        assert_eq!(result, APPMODEL_ERROR_NO_PACKAGE);
        return;
    };

    assert_eq!(result, ERROR_INSUFFICIENT_BUFFER);
    let mut full_name = vec![0; length as usize];
    // SAFETY: The buffer has the requested number of writable UTF-16 units.
    let result =
        unsafe { GetCurrentPackageFullName(&mut length, Some(PWSTR(full_name.as_mut_ptr()))) };
    assert_eq!(result, ERROR_SUCCESS);
    let full_name = full_name[..length as usize]
        .strip_suffix(&[0])
        .expect("Expected a NUL-terminated package full name");
    assert_eq!(OsString::from_wide(full_name).as_os_str(), expected);
}

#[cfg(not(windows))]
fn main() {}
