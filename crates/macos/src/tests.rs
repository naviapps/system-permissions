use super::*;

#[test]
fn automation_preserves_the_native_decision_for_each_target() {
    for prompt in [false, true] {
        for (code, status) in [
            (0, Status::Granted),
            (EVENT_NOT_PERMITTED, Status::Denied),
            (EVENT_NEEDS_CONSENT, Status::NotDetermined),
        ] {
            assert_eq!(
                automation_result(code, prompt),
                PermissionResult::Supported { value: status }
            );
        }
        assert_eq!(automation_result(-123456, prompt), API_UNAVAILABLE);
    }
    assert_eq!(
        automation_result(PROCESS_NOT_FOUND, false),
        PermissionResult::unknown()
    );
    assert_eq!(automation_result(PROCESS_NOT_FOUND, true), API_UNAVAILABLE);
}

#[test]
fn invalid_options_are_rejected_before_native_requests() {
    let permission = Descriptor::built_in("input_monitoring").unwrap();
    let options = Options::Notifications {
        notification_options: 1,
    };
    assert_eq!(
        access(&permission, Some(&options), true).unwrap(),
        PermissionResult::Failed {
            error: OperationError::InvalidOptions
        }
    );
}
