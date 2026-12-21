# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-21

### Added
- Initial pure-Rust iOS `UITextInput` / `UIKeyInput` / `UITextInputTraits` bridge (`TextInputSession`, `EditorState`, `EditorConfig`, `ContentType`, `ImeAction`, `InputEvent`, `KeyboardFrame`, `Rect`, `Error`, `self_test`) attaching via `raw-window-handle` 0.6 (`RawWindowHandle::UiKit`).
- Automated iOS Simulator verification harness (`harness/run_sim_test.sh`).
- Clean keyboard dismissal on `UIKeyInput` host views (e.g. `winit`'s `WinitView`): `TextInputSession::end` resigns any superview promoted along the UIKit responder chain and calls `host.endEditing(true)` whenever the ending session owned first responder, leaving external native responders undisturbed.
