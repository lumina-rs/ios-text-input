//! Soft-keyboard text input for self-rendered iOS apps.
//!
//! Apps that render into a single `CAMetalLayer` / `UIView` have no native
//! `UITextField` or `UITextView` responder and therefore nothing UIKit's
//! keyboard system can talk to: no QuickType autocorrect, no slide-to-type,
//! no CJK marked text, no dictation, and no keyboard-frame notifications.
//! This crate implements the *editor* side of UIKit's `UITextInput`,
//! `UIKeyInput`, and `UITextInputTraits` protocols — a hidden non-interactive
//! `UIView` attached as a subview of the caller's window handle — and exposes
//! it to Rust as a deterministic, event-shaped API.
//!
//! The host `UIView` comes from [`raw-window-handle`]'s `HasWindowHandle`
//! (`RawWindowHandle::UiKit`), so the crate works with `winit`, `SDL`, Bevy,
//! custom `UIKit` + Metal apps, or any other self-rendered iOS framework with
//! zero Objective-C/Swift compilation step.
//!
//! Everything except the UIKit bridge is platform-independent and compiles
//! with zero dependencies on non-iOS targets so consumers can unit-test IME
//! translation on desktop CI.
//!
//! [`raw-window-handle`]: https://crates.io/crates/raw-window-handle

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
mod editor;
mod error;
mod types;
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
mod utf16;

pub use error::Error;
pub use types::{
    ContentType, EditorConfig, EditorState, ImeAction, InputEvent, KeyboardFrame, Rect,
};

#[cfg(target_os = "ios")]
mod ios;

#[cfg(target_os = "ios")]
pub use ios::{TextInputSession, self_test};
