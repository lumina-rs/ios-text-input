//! Public API types: editor state, configuration, geometry, and the event
//! vocabulary.
//!
//! All text offsets in these types are **UTF-8 byte offsets** into the current
//! text and always lie on `char` boundaries; conversion to and from UIKit's
//! UTF-16 `NSString` indices happens inside the crate. Events carry explicit
//! byte ranges so that applying them is deterministic — a consumer that starts
//! from the same [`EditorState`] and applies every event in order via
//! [`EditorState::apply`] reproduces the crate's state exactly.

use std::ops::Range;

use crate::utf16::floor_char_boundary;

/// A snapshot of the editor UIKit sees: text, selection, and marked (composing)
/// region.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditorState {
    /// The full text of the field.
    pub text: String,
    /// Selection as byte offsets into `text`; empty (`start == end`) is a
    /// caret. Always normalized to `start <= end`.
    pub selection: Range<usize>,
    /// The region UIKit currently has marked as composing text (e.g. CJK
    /// conversion, dead keys, dictation preview), if any. Never empty when
    /// `Some`.
    pub compose_region: Option<Range<usize>>,
}

impl EditorState {
    /// Clamps ranges into `text`, floors offsets to `char` boundaries,
    /// normalizes ordering, and drops an empty compose region.
    pub(crate) fn normalize(&mut self) {
        self.selection = self.clamped(&self.selection.clone());
        let compose = self
            .compose_region
            .clone()
            .map(|r| self.clamped(&r))
            .filter(|r| !r.is_empty());
        self.compose_region = compose;
    }

    /// Applies one event to this state, mirroring the edit the crate applied to
    /// its own state when it emitted the event.
    ///
    /// Out-of-range offsets are clamped rather than panicking, though a clamped
    /// apply indicates states had already diverged (push corrected state via
    /// `TextInputSession::set_state` after app-side edits).
    pub fn apply(&mut self, event: &InputEvent) {
        match event {
            InputEvent::Compose {
                region,
                text,
                selection,
            } => {
                let region = self.clamped(region);
                self.text.replace_range(region.clone(), text);
                self.compose_region = if text.is_empty() {
                    None
                } else {
                    Some(region.start..region.start + text.len())
                };
                self.selection = self.clamped(selection);
            }
            InputEvent::Commit {
                region,
                text,
                cursor,
            } => {
                let region = self.clamped(region);
                self.text.replace_range(region, text);
                self.compose_region = None;
                let cursor = floor_char_boundary(&self.text, *cursor);
                self.selection = cursor..cursor;
            }
            InputEvent::ComposeRegion { region } => {
                self.compose_region = region.clone();
                self.normalize();
            }
            InputEvent::ReplaceRange { range, text } => {
                let range = self.clamped(range);
                self.text.replace_range(range.clone(), text);
                let adjust = |offset: usize| -> usize {
                    if offset <= range.start {
                        offset
                    } else if offset >= range.end {
                        offset - range.len() + text.len()
                    } else {
                        range.start + text.len().min(offset - range.start)
                    }
                };
                self.selection = adjust(self.selection.start)..adjust(self.selection.end);
                self.compose_region = self
                    .compose_region
                    .as_ref()
                    .map(|r| adjust(r.start)..adjust(r.end));
                self.normalize();
            }
            InputEvent::SetSelection { selection } => {
                self.selection = selection.clone();
                self.normalize();
            }
            InputEvent::Action(_) | InputEvent::KeyboardFrameChanged(_) | InputEvent::FocusLost => {
            }
        }
    }

    pub(crate) fn clamped(&self, r: &Range<usize>) -> Range<usize> {
        let start = floor_char_boundary(&self.text, r.start);
        let end = floor_char_boundary(&self.text, r.end);
        start.min(end)..start.max(end)
    }
}

/// A rectangle in the host `UIView`'s logical point coordinate space
/// (top-left origin, same coordinates as UIKit layout and `winit` logical
/// positions).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge in points.
    pub left: f32,
    /// Top edge in points.
    pub top: f32,
    /// Right edge in points.
    pub right: f32,
    /// Bottom edge in points.
    pub bottom: f32,
}

impl Rect {
    /// Constructs a rectangle from its point-space edges.
    #[must_use]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Width of the rectangle (`(right - left).max(0.0)`).
    #[must_use]
    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    /// Height of the rectangle (`(bottom - top).max(0.0)`).
    #[must_use]
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }
}

/// Soft-keyboard frame geometry reported by UIKit keyboard notifications,
/// converted into the host `UIView`'s logical point coordinate space and
/// intersected with the host view's bounds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KeyboardFrame {
    /// The portion of the host `UIView` occluded by the software keyboard, or
    /// `None` when the keyboard is hidden or does not overlap the view.
    pub occluded: Option<Rect>,
    /// UIKit's keyboard animation duration in seconds (`0.0` when immediate).
    pub animation_duration_secs: f64,
}

/// How the iOS keyboard should be configured for a session (`UITextInputTraits`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditorConfig {
    /// What kind of content the field holds (keyboard layout, auto-cap, secure entry).
    pub content_type: ContentType,
    /// The action advertised on the keyboard's return key (`UIReturnKeyType`).
    pub action: ImeAction,
    /// Whether autocorrection and spell checking are enabled. Forced off for
    /// [`ContentType::Password`].
    pub autocorrect: bool,
    /// Whether pressing Return inserts `\n` (`true`) instead of emitting
    /// [`InputEvent::Action`] (`false`).
    pub multiline: bool,
}

impl EditorConfig {
    /// Creates a default configuration ([`ContentType::Text`],
    /// [`ImeAction::Done`], autocorrect enabled, single-line).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the field's [`ContentType`].
    #[must_use]
    pub fn content_type(mut self, content_type: ContentType) -> Self {
        self.content_type = content_type;
        self
    }

    /// Sets the [`ImeAction`] advertised on the keyboard's return key.
    #[must_use]
    pub fn action(mut self, action: ImeAction) -> Self {
        self.action = action;
        self
    }

    /// Sets whether autocorrection and spell checking are enabled.
    ///
    /// Ignored (forced off) when `content_type` is [`ContentType::Password`].
    #[must_use]
    pub fn autocorrect(mut self, autocorrect: bool) -> Self {
        self.autocorrect = autocorrect;
        self
    }

    /// Sets whether Return inserts a newline instead of emitting
    /// [`InputEvent::Action`].
    #[must_use]
    pub fn multiline(mut self, multiline: bool) -> Self {
        self.multiline = multiline;
        self
    }
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            content_type: ContentType::Text,
            action: ImeAction::Done,
            autocorrect: true,
            multiline: false,
        }
    }
}

/// Content type of the edited field, mapped to `UIKeyboardType`,
/// `UITextAutocapitalizationType`, and `isSecureTextEntry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContentType {
    /// Free-form text (sentence capitalization on).
    Text,
    /// Password: `isSecureTextEntry = true`, no autocorrect/spellcheck/smart quotes.
    Password,
    /// Numeric input (`UIKeyboardTypeNumbersAndPunctuation`, preserving minus, decimal, and Return).
    Number,
    /// Phone-number keypad (`UIKeyboardTypePhonePad`).
    Phone,
    /// Email address (`UIKeyboardTypeEmailAddress`, no auto-capitalization).
    Email,
    /// URI (`UIKeyboardTypeURL`, no auto-capitalization).
    Uri,
}

/// The return-key label advertised to UIKit (`UIReturnKeyType`) and emitted on
/// single-line Return press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImeAction {
    /// Default return key (`UIReturnKeyDefault`).
    None,
    /// "Done" (`UIReturnKeyDone`).
    Done,
    /// "Go" (`UIReturnKeyGo`).
    Go,
    /// "Next" (`UIReturnKeyNext`).
    Next,
    /// Focus the previous field (mapped to `UIReturnKeyDefault` on iOS).
    Previous,
    /// "Search" (`UIReturnKeySearch`).
    Search,
    /// "Send" (`UIReturnKeySend`).
    Send,
}

/// One edit or keyboard lifecycle event from UIKit, in the order it happened.
///
/// Ranges are UTF-8 byte offsets into the text *as it was when the event was
/// emitted* (after applying all earlier events); `cursor` and `selection`
/// fields are byte offsets into the text *after* this event's edit.
/// [`EditorState::apply`] implements these rules mechanically.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum InputEvent {
    /// `setMarkedText:selectedRange:`: replace `region` with `text`; `text`
    /// becomes the new compose region (cleared if empty); selection becomes
    /// `selection` (normalized byte range in post-edit document coordinates,
    /// allowing non-empty clause highlights for CJK conversion).
    Compose {
        /// Bytes replaced (the previous compose region, or the selection).
        region: Range<usize>,
        /// The new marked text.
        text: String,
        /// Post-edit selection within the document.
        selection: Range<usize>,
    },
    /// `insertText:`: replace `region` with `text`; compose region clears;
    /// selection collapses to `cursor`.
    Commit {
        /// Bytes replaced (the previous compose region, or the selection).
        region: Range<usize>,
        /// The inserted text.
        text: String,
        /// Post-edit byte offset the selection collapses to.
        cursor: usize,
    },
    /// `unmarkText`: clear the compose region (`None`) while keeping the text
    /// and selection intact.
    ComposeRegion {
        /// The new compose region, if any.
        region: Option<Range<usize>>,
    },
    /// `replaceRange:withText:` or `deleteBackward`: replace `range` with
    /// `text` (empty for deletion). Selection and compose offsets adjust
    /// mechanically per [`EditorState::apply`].
    ReplaceRange {
        /// Bytes replaced.
        range: Range<usize>,
        /// Replacement text (empty for plain deletion).
        text: String,
    },
    /// `setSelectedTextRange:`: UIKit moved the cursor or selection (e.g.
    /// spacebar trackpad gesture or hardware arrow keys).
    SetSelection {
        /// The new selection (normalized `start <= end`).
        selection: Range<usize>,
    },
    /// The user pressed the Return/action key on a single-line field.
    Action(ImeAction),
    /// The software keyboard frame changed (shown, resized, rotated, or hidden).
    KeyboardFrameChanged(KeyboardFrame),
    /// UIKit resigned first responder externally (e.g. user tapped the iPad
    /// dismiss-keyboard key or another native view took focus), not via
    /// `TextInputSession::end`.
    FocusLost,
}
