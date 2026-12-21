//! iOS-only internals: main-thread dispatch, `UITextPosition`/`UITextRange`
//! wrappers, the hidden `UIView` implementing `UITextInput` / `UIKeyInput` /
//! `UITextInputTraits`, and [`TextInputSession`].
//!
//! Every `unsafe` call in the crate is confined to this module behind local
//! `#[allow(unsafe_code)]`; nothing exported is `unsafe`.

mod main_thread;
mod position;
mod session;
mod view;

pub use session::{TextInputSession, self_test};
