use super::*;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{TryRecvError, channel};

#[test]
fn event_posting_only_requests_access_after_a_denied_preflight() {
    let observation = request_event_posting(|| true, || panic!("already granted"), || false);
    assert_eq!(observation, supported(Status::Granted));
    for granted in [false, true] {
        let observation = request_event_posting(|| false, || granted, || false);
        assert_eq!(observation, boolean_status(granted));
    }
}

#[test]
fn event_posting_checks_cancellation_before_and_after_native_effects() {
    use std::cell::Cell;

    let cancelled = Cell::new(true);
    assert_eq!(
        request_event_posting(
            || panic!("cancelled before preflight"),
            || panic!("cancelled before request"),
            || cancelled.get()
        ),
        CANCELLED
    );
    cancelled.set(false);
    assert_eq!(
        request_event_posting(
            || {
                cancelled.set(true);
                false
            },
            || panic!("cancelled between preflight and request"),
            || cancelled.get()
        ),
        CANCELLED
    );
    cancelled.set(false);
    assert_eq!(
        request_event_posting(
            || false,
            || {
                cancelled.set(true);
                true
            },
            || cancelled.get()
        ),
        CANCELLED
    );
}

#[derive(Clone)]
struct Fixture {
    operations: Arc<Mutex<VecDeque<Operation>>>,
}

enum Operation {
    Observe(Box<dyn FnOnce(Status) + Send>),
    Request(UNAuthorizationOptions, Box<dyn FnOnce(bool) + Send>),
}

impl NotificationCenter for Fixture {
    fn read(&self, complete: impl FnOnce(Status) + Send + 'static) {
        self.operations
            .lock()
            .unwrap()
            .push_back(Operation::Observe(Box::new(complete)));
    }

    fn request(
        &self,
        options: UNAuthorizationOptions,
        complete: impl FnOnce(bool) + Send + 'static,
    ) {
        self.operations
            .lock()
            .unwrap()
            .push_back(Operation::Request(options, Box::new(complete)));
    }
}

impl Fixture {
    fn pop(&self) -> Option<Operation> {
        self.operations.lock().unwrap().pop_front()
    }

    fn observe(&self, status: Status) {
        let Some(Operation::Observe(complete)) = self.pop() else {
            panic!("expected a settings observation");
        };
        complete(status);
    }

    fn request_result(&self, expected: UNAuthorizationOptions, success: bool) {
        let Some(Operation::Request(options, complete)) = self.pop() else {
            panic!("expected an explicit authorization request");
        };
        assert_eq!(options, expected);
        complete(success);
    }
}

#[test]
fn requests_use_reobserved_status_and_never_treat_framework_success_as_a_grant() {
    let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Provisional;
    for status in [
        Status::Provisional,
        Status::Granted,
        Status::Denied,
        Status::NotDetermined,
    ] {
        let center = Fixture {
            operations: Arc::default(),
        };
        let (sender, result) = channel();
        notification_access(
            center.clone(),
            true,
            options,
            || false,
            move |value| {
                sender.send(value).unwrap();
            },
        );
        center.observe(Status::NotDetermined);
        center.request_result(options, true);
        assert_eq!(result.try_recv(), Err(TryRecvError::Empty));
        center.observe(status);
        assert_eq!(result.try_recv().unwrap(), supported(status));
        assert!(center.pop().is_none());
    }
}

#[test]
fn passive_observations_and_existing_authorization_never_prompt() {
    for (request, status, expected) in [
        (
            false,
            Status::NotDetermined,
            supported(Status::NotDetermined),
        ),
        (false, Status::Unknown, supported(Status::Unknown)),
        (true, Status::Unknown, API_UNAVAILABLE),
        (true, Status::Granted, supported(Status::Granted)),
        (true, Status::Provisional, supported(Status::Provisional)),
        (true, Status::Denied, supported(Status::Denied)),
    ] {
        let center = Fixture {
            operations: Arc::default(),
        };
        let (sender, result) = channel();
        notification_access(
            center.clone(),
            request,
            UNAuthorizationOptions::empty(),
            || false,
            move |value| {
                sender.send(value).unwrap();
            },
        );
        center.observe(status);
        assert_eq!(result.try_recv().unwrap(), expected);
        assert!(center.pop().is_none());
    }
}

#[test]
fn request_failures_skip_reobservation_and_cancellation_skips_pending_native_effects() {
    for cancel_at in [Some(0), Some(1), Some(2), None] {
        let center = Fixture {
            operations: Arc::default(),
        };
        let cancelled = Arc::new(AtomicBool::new(cancel_at == Some(0)));
        let cancellation = Arc::clone(&cancelled);
        let (sender, result) = channel();
        let options = UNAuthorizationOptions::Alert;
        notification_access(
            center.clone(),
            true,
            options,
            move || cancellation.load(Ordering::Acquire),
            move |value| sender.send(value).unwrap(),
        );
        if cancel_at != Some(0) {
            cancelled.store(cancel_at == Some(1), Ordering::Release);
            center.observe(Status::NotDetermined);
        }
        if !matches!(cancel_at, Some(0 | 1)) {
            cancelled.store(cancel_at == Some(2), Ordering::Release);
            center.request_result(options, cancel_at.is_some());
        }
        assert_eq!(
            result.try_recv().unwrap(),
            if cancel_at.is_some() {
                CANCELLED
            } else {
                API_UNAVAILABLE
            }
        );
        assert!(center.pop().is_none());
    }
}

#[test]
fn notification_wire_flags_use_named_platform_flags_and_ignore_future_bits() {
    assert_eq!(
        notification_mask((1 << 0) | (1 << 4) | (1 << 63)),
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Provisional,
    );
    assert_eq!(notification_mask(0), UNAuthorizationOptions::empty());
}
