# ios-text-input

Soft-keyboard text input for self-rendered iOS applications: the editor side of
UIKit's `UITextInput`, `UIKeyInput`, and `UITextInputTraits` protocols, exposed
to Rust as a deterministic, event-shaped API.

Self-rendered iOS apps (games, custom GPU UI toolkits, canvas apps) draw into a
single `CAMetalLayer` / `UIView` with no native `UITextField` or `UITextView`
responder — leaving UIKit's keyboard system with nothing to attach to for
QuickType autocorrect, slide-to-type, CJK marked text, dictation, or keyboard
frame avoidance. `ios-text-input` bridges that gap in pure Rust (`objc2` +
`objc2-ui-kit`) with no Objective-C/Swift compiler step.

## Design

- **Event-shaped, end to end.** Every `UIKeyInput` / `UITextInput` edit
  (`insertText:`, `deleteBackward`, `setMarkedText:selectedRange:`,
  `unmarkText`, `replaceRange:withText:`, `setSelectedTextRange:`) is applied
  immediately to Rust-owned `EditorState` and emitted as an `InputEvent`
  carrying explicit UTF-8 byte ranges. Consumers mirror state mechanically via
  `EditorState::apply`.
- **Framework-agnostic (`raw-window-handle` 0.6).** `TextInputSession::begin`
  takes any `&impl HasWindowHandle` returning `RawWindowHandle::UiKit`, so it
  works with `winit`, `SDL`, Bevy, or custom UIKit + Metal apps.
- **Touch-transparent hidden responder.** Attaches a `1×1` `alpha = 0`,
  `userInteractionEnabled = false` subview so UIKit accepts
  `becomeFirstResponder` and anchors CJK candidate popups without intercepting
  touches meant for the app's surface.
- **Live keyboard occlusion geometry.** Observes UIKit keyboard frame
  notifications (`UIKeyboardWillChangeFrameNotification`,
  `UIKeyboardDidChangeFrameNotification`, `UIKeyboardWillHideNotification`),
  converts the frame into the host `UIView`'s logical point space, and reports
  the occluded rectangle via `InputEvent::KeyboardFrameChanged` and
  `TextInputSession::keyboard_frame`.
- **Zero host dependencies.** On non-iOS targets, all public types and the
  editor state machine compile with zero dependencies so apps can unit-test IME
  translation on desktop CI.

## Quickstart

```rust,ignore
use ios_text_input::{
    ContentType, EditorConfig, EditorState, ImeAction, Rect, TextInputSession,
};

let config = EditorConfig::new()
    .content_type(ContentType::Text)
    .action(ImeAction::Done)
    .autocorrect(true)
    .multiline(false);

let mut state = EditorState::default();
let session = TextInputSession::begin(&window, config, state.clone())?;

// Optional: wake your sleeping event loop as soon as UIKit enqueues edits.
session.set_on_event(move || {
    // e.g. window.request_redraw()
});

// Keep CJK candidate windows and edit menus anchored to the caret (in view points).
session.set_cursor_rect(Rect::new(24.0, 120.0, 26.0, 142.0));

// Each frame, drain events and mirror state:
for event in session.events() {
    state.apply(&event);
}

// When app code mutates the field directly (undo, paste, selection tap):
session.set_state(state.clone());

// End the session (or drop it) to resign first responder and dismiss the keyboard:
session.end();
```

## Verification

Host unit tests and strict clippy:

```bash
cargo test
cargo lint
cargo clippy --target aarch64-apple-ios-sim --lib -- -D warnings
```

End-to-end iOS Simulator verification (requires macOS + Xcode iOS Simulator):

```bash
./harness/run_sim_test.sh
```

## AI built, human stewarded

This crate is written with AI, and stewarded by a person. Direction, scope,
review, and the decision to merge anything are human, and someone who can say
why the code is there answers for it when it turns out to be wrong.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option.
