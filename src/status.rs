/// What the system reports about a permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Status {
    /// Access is allowed.
    Granted,
    /// Access is allowed to part of the data, or to some of the applications.
    Limited,
    /// This system lets every desktop application do this. There is nothing to request.
    NotRequired,
    /// Notifications arrive quietly until the user decides.
    Provisional,
    /// The user has not decided. A request prompts, if the platform offers one.
    NotDetermined,
    /// Access is missing, and the system does not say whether the user refused it. macOS also
    /// reports this for [`Calendars`](crate::Permission::Calendars) if the user allowed only
    /// adding events.
    ///
    /// Request access if the platform offers that. If access is still missing when the user
    /// returns, offer the system settings.
    NotGranted,
    /// Access was refused. A request does not prompt, so offer the system settings.
    Denied,
    /// A policy, or a missing declaration in the Windows package manifest, prevents access.
    Restricted,
    /// The system reported a state that this version of the crate does not know.
    Unknown,
}

impl Status {
    /// Whether the application has at least some access.
    pub const fn allows_access(self) -> bool {
        matches!(
            self,
            Self::Granted | Self::Limited | Self::NotRequired | Self::Provisional
        )
    }
}
