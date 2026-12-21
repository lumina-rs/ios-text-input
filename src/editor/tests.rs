use super::*;
use crate::types::{ContentType, ImeAction, Rect};

/// Verifies the fundamental contract: replaying every emitted event through
/// `EditorState::apply` from `initial` reproduces `editor.state()` exactly.
fn assert_mirror_in_sync(editor: &mut Editor, mirror: &mut EditorState) -> Vec<InputEvent> {
    let events = editor.drain_events();
    for ev in &events {
        mirror.apply(ev);
    }
    assert_eq!(mirror, editor.state());
    events
}

#[test]
fn insert_text_commits_and_advances_cursor() {
    let initial = EditorState::default();
    let mut mirror = initial.clone();
    let mut ed = Editor::new(EditorConfig::new(), initial);
    assert!(!ed.has_text());

    ed.insert_text("Hello");
    assert!(ed.has_text());
    let evs = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(
        evs,
        vec![InputEvent::Commit {
            region: 0..0,
            text: "Hello".into(),
            cursor: 5,
        }]
    );
    assert_eq!(ed.state().text, "Hello");
    assert_eq!(ed.state().selection, 5..5);
}

#[test]
fn single_line_newline_emits_action_and_unmarks() {
    let initial = EditorState::default();
    let mut mirror = initial.clone();
    let cfg = EditorConfig::new().action(ImeAction::Search);
    let mut ed = Editor::new(cfg, initial);

    ed.set_marked_text(Some("rust"), 4, 0);
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(ed.state().compose_region, Some(0..4));

    ed.insert_text("\n");
    let evs = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(
        evs,
        vec![
            InputEvent::ComposeRegion { region: None },
            InputEvent::Action(ImeAction::Search),
        ]
    );
    assert_eq!(ed.state().text, "rust");
    assert_eq!(ed.state().compose_region, None);
}

#[test]
fn multiline_newline_inserts_literal_newline() {
    let initial = EditorState {
        text: "line1".into(),
        selection: 5..5,
        compose_region: None,
    };
    let mut mirror = initial.clone();
    let mut ed = Editor::new(EditorConfig::new().multiline(true), initial);

    ed.insert_text("\n");
    let evs = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(
        evs,
        vec![InputEvent::Commit {
            region: 5..5,
            text: "\n".into(),
            cursor: 6,
        }]
    );
    assert_eq!(ed.state().text, "line1\n");
}

#[test]
fn marked_text_flow_japanese_clauses_and_unmark() {
    let initial = EditorState {
        text: "前後".into(),
        selection: 3..3, // between 前 (3 bytes, 1 u16) and 後 (3 bytes, 1 u16)
        compose_region: None,
    };
    let mut mirror = initial.clone();
    let mut ed = Editor::new(EditorConfig::new(), initial);

    // Type "にほんご" with first 2 UTF-16 chars ("にほ") highlighted as active clause.
    ed.set_marked_text(Some("にほんご"), 0, 2);
    let evs = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(
        evs,
        vec![InputEvent::Compose {
            region: 3..3,
            text: "にほんご".into(),
            selection: 3..9, // "にほ" = 6 bytes after "前" (3 bytes)
        }]
    );
    assert_eq!(ed.marked_utf16_range(), Some(1..5));
    assert_eq!(ed.selected_utf16_range(), 1..3);

    // Replace marked text with converted kanji "日本語", caret at end (3 u16 units).
    ed.set_marked_text(Some("日本語"), 3, 0);
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(ed.state().text, "前日本語後");
    assert_eq!(ed.state().compose_region, Some(3..12));
    assert_eq!(ed.state().selection, 12..12);

    // Confirm with unmarkText.
    ed.unmark_text();
    let evs = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(evs, vec![InputEvent::ComposeRegion { region: None }]);
    assert_eq!(ed.state().text, "前日本語後");
    assert_eq!(ed.state().compose_region, None);
}

#[test]
fn empty_marked_text_clears_compose_region() {
    let initial = EditorState::default();
    let mut mirror = initial.clone();
    let mut ed = Editor::new(EditorConfig::new(), initial);

    ed.set_marked_text(Some("ab"), 2, 0);
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    ed.set_marked_text(None, 0, 0);
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(ed.state().text, "");
    assert_eq!(ed.state().compose_region, None);
    assert_eq!(ed.state().selection, 0..0);
}

#[test]
fn delete_backward_handles_selection_emoji_and_empty_start() {
    let initial = EditorState {
        text: "hi👋🏽!".into(),
        selection: 13..13, // after '!'
        compose_region: None,
    };
    let mut mirror = initial.clone();
    let mut ed = Editor::new(EditorConfig::new(), initial);

    ed.delete_backward(); // deletes '!'
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(ed.state().text, "hi👋🏽");

    ed.delete_backward(); // deletes whole "👋🏽" cluster, not just skin tone
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(ed.state().text, "hi");

    // Select all and delete backward.
    ed.set_selected_utf16_range(0, 2);
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    ed.delete_backward();
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(ed.state().text, "");

    // Backspace at position 0 is a no-op.
    ed.delete_backward();
    assert!(ed.drain_events().is_empty());
}

#[test]
fn replace_utf16_range_autocorrects_and_collapses_selection() {
    let initial = EditorState {
        text: "😀 teh".into(),
        // "😀" = 4 bytes (2 u16), " " = 1 byte (1 u16), "teh" = 3 bytes (3 u16)
        selection: 5..8, // "teh" selected
        compose_region: None,
    };
    let mut mirror = initial.clone();
    let mut ed = Editor::new(EditorConfig::new(), initial);

    // QuickType replaces UTF-16 range 3..6 ("teh") with "the".
    ed.replace_utf16_range(3, 6, "the");
    let _ = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(ed.state().text, "😀 the");
    assert_eq!(ed.state().selection, 8..8);
}

#[test]
fn offset_position_returns_none_out_of_bounds() {
    let ed = Editor::new(
        EditorConfig::new().content_type(ContentType::Email),
        EditorState {
            text: "a😀b".into(), // UTF-16 length: 1 + 2 + 1 = 4
            selection: 0..0,
            compose_region: None,
        },
    );
    assert_eq!(ed.document_utf16_len(), 4);
    assert_eq!(ed.offset_position(0, -1), None);
    assert_eq!(ed.offset_position(0, 0), Some(0));
    assert_eq!(ed.offset_position(0, 4), Some(4));
    assert_eq!(ed.offset_position(4, 1), None);
    assert_eq!(ed.offset_position(2, -2), Some(0));
    assert_eq!(ed.text_in_utf16_range(1, 3), "😀");
}

#[test]
fn keyboard_frame_deduplicates_and_emits_on_change() {
    let initial = EditorState::default();
    let mut mirror = initial.clone();
    let mut ed = Editor::new(EditorConfig::new(), initial);

    let shown = KeyboardFrame {
        occluded: Some(Rect::new(0.0, 520.0, 393.0, 852.0)),
        animation_duration_secs: 0.25,
    };
    assert!(ed.record_keyboard_frame(shown));
    assert!(!ed.record_keyboard_frame(shown));
    let evs = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(evs, vec![InputEvent::KeyboardFrameChanged(shown)]);
    assert_eq!(ed.keyboard_frame(), shown);

    let hidden = KeyboardFrame {
        occluded: None,
        animation_duration_secs: 0.25,
    };
    assert!(ed.record_keyboard_frame(hidden));
    let evs = assert_mirror_in_sync(&mut ed, &mut mirror);
    assert_eq!(evs, vec![InputEvent::KeyboardFrameChanged(hidden)]);
}
