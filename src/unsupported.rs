use crate::{Error, Permission, Status, Support};

pub(crate) fn support(_: &Permission) -> Support {
    Support {
        status: false,
        request: false,
        open_settings: false,
    }
}

pub(crate) fn status(_: &Permission) -> Result<Status, Error> {
    Err(Error::Unsupported)
}

pub(crate) fn request(
    _: &Permission,
    _: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    Err(Error::Unsupported)
}

pub(crate) fn open_settings(_: &Permission) -> Result<(), Error> {
    Err(Error::Unsupported)
}
