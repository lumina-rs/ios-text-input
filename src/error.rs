//! Crate error type.
//!
//! One uniform error enum on every target so consumers can write
//! cross-platform error handling without `#[cfg(target_os = "ios")]` guards.

use std::fmt;

/// Errors surfaced by `ios-text-input`.
///
/// Nothing caller-triggerable panics: invalid handles, detached views, or
/// double sessions degrade into these variants instead of aborting.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The window handle could not be retrieved or was not a UIKit handle.
    InvalidWindowHandle(String),
    /// A text-input session is already active; end it before beginning another.
    SessionActive,
    /// The host `UIView` is not attached to a `UIWindow`, so UIKit cannot make
    /// the hidden text-input subview first responder.
    ViewNotInWindow,
    /// UIKit declined `becomeFirstResponder` for the hidden input view.
    FirstResponderDeclined,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidWindowHandle(detail) => {
                write!(f, "invalid UIKit window handle: {detail}")
            }
            Error::SessionActive => {
                write!(f, "a text-input session is already active")
            }
            Error::ViewNotInWindow => {
                write!(f, "host UIView is not attached to a UIWindow")
            }
            Error::FirstResponderDeclined => {
                write!(f, "UIKit declined becomeFirstResponder")
            }
        }
    }
}

impl std::error::Error for Error {}
