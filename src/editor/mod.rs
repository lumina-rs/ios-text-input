//! Pure, host-testable state machine implementing UIKit's `UITextInput` and
//! `UIKeyInput` editing contract.
//!
//! Every mutator updates [`EditorState`] via [`EditorState::apply`] **before**
//! queueing the corresponding [`InputEvent`], so any `UITextInput` getter
//! (`textInRange:`, `selectedTextRange`, `markedTextRange`, `hasText`) called
//! immediately afterward by UIKit sees the updated document, and any consumer
//! mirroring events via [`EditorState::apply`] reproduces the exact same state
//! by construction.

#[cfg(test)]
mod tests;

use std::ops::Range;

use crate::types::{EditorConfig, EditorState, InputEvent, KeyboardFrame};
use crate::utf16::{byte_for_utf16, prev_grapheme_boundary, utf16_for_byte, utf16_len};

/// The editing state machine behind one iOS text-input session.
pub(crate) struct Editor {
    config: EditorConfig,
    state: EditorState,
    keyboard_frame: KeyboardFrame,
    pending: Vec<InputEvent>,
}

impl Editor {
    pub fn new(config: EditorConfig, mut initial: EditorState) -> Self {
        initial.normalize();
        Self {
            config,
            state: initial,
            keyboard_frame: KeyboardFrame::default(),
            pending: Vec::new(),
        }
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn keyboard_frame(&self) -> KeyboardFrame {
        self.keyboard_frame
    }

    /// App-side state push (`set_state`). Emits no events because the consumer
    /// already knows about its own edit. Returns `(text_changed, selection_changed)`.
    pub fn set_state(&mut self, mut state: EditorState) -> (bool, bool) {
        state.normalize();
        let text_changed = self.state.text != state.text;
        let selection_changed = self.state.selection != state.selection
            || self.state.compose_region != state.compose_region;
        self.state = state;
        (text_changed, selection_changed)
    }

    /// Drains queued events in emission order.
    pub fn drain_events(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.pending)
    }

    /// Whether any events are waiting to be drained.
    pub fn has_pending_events(&self) -> bool {
        !self.pending.is_empty()
    }

    fn apply_and_emit(&mut self, event: InputEvent) {
        self.state.apply(&event);
        self.pending.push(event);
    }

    /// The byte range an insert or mark replaces: the active compose region
    /// when present, otherwise the current selection.
    fn replace_target(&self) -> Range<usize> {
        self.state
            .compose_region
            .clone()
            .unwrap_or_else(|| self.state.selection.clone())
    }

    // --- UIKeyInput -------------------------------------------------------

    pub fn has_text(&self) -> bool {
        !self.state.text.is_empty()
    }

    pub fn insert_text(&mut self, text: &str) {
        // On iOS, pressing Return/Done/Search/Send/Go/Next on a soft keyboard
        // delivers `insertText:"\n"`. For single-line fields, commit any active
        // marked text and emit `InputEvent::Action` instead of inserting `\n`.
        if !self.config.multiline && text == "\n" {
            if self.state.compose_region.is_some() {
                self.apply_and_emit(InputEvent::ComposeRegion { region: None });
            }
            self.apply_and_emit(InputEvent::Action(self.config.action));
            return;
        }

        let region = self.replace_target();
        let cursor = region.start + text.len();
        self.apply_and_emit(InputEvent::Commit {
            region,
            text: text.to_owned(),
            cursor,
        });
    }

    pub fn delete_backward(&mut self) {
        if !self.state.selection.is_empty() {
            let range = self.state.selection.clone();
            self.apply_and_emit(InputEvent::ReplaceRange {
                range,
                text: String::new(),
            });
            return;
        }

        let cursor = self.state.selection.start;
        if cursor == 0 {
            return;
        }
        let prev = prev_grapheme_boundary(&self.state.text, cursor);
        if prev < cursor {
            self.apply_and_emit(InputEvent::ReplaceRange {
                range: prev..cursor,
                text: String::new(),
            });
        }
    }

    // --- UITextInput mutations --------------------------------------------

    /// `setMarkedText:selectedRange:` where `sel_loc_u16` and `sel_len_u16` are
    /// UTF-16 code-unit offsets **relative to `marked_text`** (matching UIKit).
    pub fn set_marked_text(
        &mut self,
        marked_text: Option<&str>,
        sel_loc_u16: usize,
        sel_len_u16: usize,
    ) {
        let marked = marked_text.unwrap_or("");
        let region = self.replace_target();
        let sel_start_rel = byte_for_utf16(marked, sel_loc_u16);
        let sel_end_rel = byte_for_utf16(marked, sel_loc_u16.saturating_add(sel_len_u16));
        let sel_start = region.start + sel_start_rel.min(sel_end_rel);
        let sel_end = region.start + sel_start_rel.max(sel_end_rel);
        self.apply_and_emit(InputEvent::Compose {
            region,
            text: marked.to_owned(),
            selection: sel_start..sel_end,
        });
    }

    /// `unmarkText`: commits the active compose region in place.
    pub fn unmark_text(&mut self) {
        if self.state.compose_region.is_some() {
            self.apply_and_emit(InputEvent::ComposeRegion { region: None });
        }
    }

    /// `replaceRange:withText:` where `start_u16..end_u16` are UTF-16 document
    /// offsets. Used by QuickType autocorrect, predictive bar, and dictation.
    pub fn replace_utf16_range(&mut self, start_u16: usize, end_u16: usize, text: &str) {
        let a = byte_for_utf16(&self.state.text, start_u16);
        let b = byte_for_utf16(&self.state.text, end_u16);
        let range = a.min(b)..a.max(b);
        let old_sel = self.state.selection.clone();
        let touched_selection = !(old_sel.end < range.start || old_sel.start > range.end);

        self.apply_and_emit(InputEvent::ReplaceRange {
            range: range.clone(),
            text: text.to_owned(),
        });

        // When QuickType replaces text overlapping or bordering the selection,
        // collapse the caret to the end of the replacement to match UITextView.
        if touched_selection {
            let end_pos = range.start + text.len();
            let desired = end_pos..end_pos;
            if self.state.selection != desired {
                self.apply_and_emit(InputEvent::SetSelection { selection: desired });
            }
        }
    }

    /// `setSelectedTextRange:` where `start_u16..end_u16` are UTF-16 document
    /// offsets.
    pub fn set_selected_utf16_range(&mut self, start_u16: usize, end_u16: usize) {
        let a = byte_for_utf16(&self.state.text, start_u16);
        let b = byte_for_utf16(&self.state.text, end_u16);
        let selection = a.min(b)..a.max(b);
        if selection != self.state.selection {
            self.apply_and_emit(InputEvent::SetSelection { selection });
        }
    }

    // --- UITextInput queries (UTF-16 document coordinates) ----------------

    pub fn document_utf16_len(&self) -> usize {
        utf16_len(&self.state.text)
    }

    pub fn selected_utf16_range(&self) -> Range<usize> {
        let start = utf16_for_byte(&self.state.text, self.state.selection.start);
        let end = utf16_for_byte(&self.state.text, self.state.selection.end);
        start..end
    }

    pub fn marked_utf16_range(&self) -> Option<Range<usize>> {
        self.state.compose_region.as_ref().map(|r| {
            let start = utf16_for_byte(&self.state.text, r.start);
            let end = utf16_for_byte(&self.state.text, r.end);
            start..end
        })
    }

    pub fn text_in_utf16_range(&self, start_u16: usize, end_u16: usize) -> String {
        let a = byte_for_utf16(&self.state.text, start_u16);
        let b = byte_for_utf16(&self.state.text, end_u16);
        self.state
            .text
            .get(a.min(b)..a.max(b))
            .unwrap_or_default()
            .to_owned()
    }

    /// Computes `pos_u16 + delta`, returning `None` when out of `[0, len]`.
    ///
    /// UIKit's `UITextInputStringTokenizer` relies on out-of-bounds offsets
    /// returning `nil` rather than clamping.
    pub fn offset_position(&self, pos_u16: usize, delta: isize) -> Option<usize> {
        let len = i128::try_from(self.document_utf16_len()).ok()?;
        let base = i128::try_from(pos_u16).ok()?;
        let delta = i128::try_from(delta).ok()?;
        let target = base.checked_add(delta)?;
        if target < 0 || target > len {
            return None;
        }
        usize::try_from(target).ok()
    }

    // --- Keyboard & responder lifecycle -----------------------------------

    pub fn record_keyboard_frame(&mut self, frame: KeyboardFrame) -> bool {
        if self.keyboard_frame.occluded == frame.occluded {
            return false;
        }
        self.keyboard_frame = frame;
        self.apply_and_emit(InputEvent::KeyboardFrameChanged(frame));
        true
    }

    pub fn record_focus_lost(&mut self) {
        self.apply_and_emit(InputEvent::FocusLost);
    }
}
