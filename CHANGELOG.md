# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Initial pure-Rust iOS `UITextInput` / `UIKeyInput` / `UITextInputTraits` bridge (`TextInputSession`, `EditorState`, `EditorConfig`, `ContentType`, `ImeAction`, `InputEvent`, `KeyboardFrame`, `Rect`, `Error`, `self_test`) attaching via `raw-window-handle` 0.6 (`RawWindowHandle::UiKit`).
- Automated iOS Simulator verification harness (`harness/run_sim_test.sh`).
