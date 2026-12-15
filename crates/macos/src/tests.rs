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

#[test]
fn authorization_adapters_keep_framework_specific_states_and_future_values() {
    use crate::authorization::{
        av_status, contacts_status, events_status, notification_status, photos_status,
        speech_status,
    };
    use objc2_av_foundation::AVAuthorizationStatus;
    use objc2_contacts::CNAuthorizationStatus;
    use objc2_event_kit::EKAuthorizationStatus;
    use objc2_photos::PHAuthorizationStatus;
    use objc2_speech::SFSpeechRecognizerAuthorizationStatus;
    use objc2_user_notifications::UNAuthorizationStatus;

    for (raw, status) in [
        (0, Status::NotDetermined),
        (1, Status::Restricted),
        (2, Status::Denied),
        (3, Status::Granted),
        (isize::MAX, Status::Unknown),
    ] {
        assert_eq!(av_status(AVAuthorizationStatus(raw)), status);
        assert_eq!(contacts_status(CNAuthorizationStatus(raw)), status);
    }
    assert_eq!(
        contacts_status(CNAuthorizationStatus::Limited),
        Status::Unknown
    );
    assert_eq!(
        events_status(EKAuthorizationStatus::FullAccess),
        Status::Granted
    );
    assert_eq!(
        events_status(EKAuthorizationStatus::WriteOnly),
        Status::Limited
    );
    assert_eq!(
        photos_status(PHAuthorizationStatus::Limited),
        Status::Limited
    );
    assert_eq!(
        speech_status(SFSpeechRecognizerAuthorizationStatus::Denied),
        Status::Denied,
    );
    assert_eq!(
        speech_status(SFSpeechRecognizerAuthorizationStatus::Restricted),
        Status::Restricted,
    );
    for (raw, expected) in [
        (2, Status::Granted),
        (3, Status::Provisional),
        (4, Status::Ephemeral),
        (isize::MAX, Status::Unknown),
    ] {
        assert_eq!(notification_status(UNAuthorizationStatus(raw)), expected);
    }
}
