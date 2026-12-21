//! Rust staticlib side of the iOS Simulator verification harness.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;

use ios_text_input::{
    ContentType, EditorConfig, EditorState, ImeAction, InputEvent, Rect, TextInputSession,
    self_test,
};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, UiKitWindowHandle, WindowHandle,
};

struct RawUiViewHandle {
    ui_view: NonNull<c_void>,
}

impl HasWindowHandle for RawUiViewHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = RawWindowHandle::UiKit(UiKitWindowHandle::new(self.ui_view));
        // SAFETY: `RawUiViewHandle` only lives for the duration of the
        // synchronous FFI call from Swift where `ui_view` is a live `UIView`.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

struct LiveHarness {
    session: Option<TextInputSession>,
    mirror: EditorState,
    wake_count: u64,
}

static LIVE: Mutex<LiveHarness> = Mutex::new(LiveHarness {
    session: None,
    mirror: EditorState {
        text: String::new(),
        selection: 0..0,
        compose_region: None,
    },
    wake_count: 0,
});

#[unsafe(no_mangle)]
pub extern "C" fn harness_run_self_test(ui_view: *mut c_void) -> i32 {
    let Some(ptr) = NonNull::new(ui_view) else {
        println!("HARNESS_FAIL null ui_view");
        return 1;
    };
    let handle = RawUiViewHandle { ui_view: ptr };
    match self_test(&handle) {
        Ok(()) => {
            println!("HARNESS_SELF_TEST_PASS");
            0
        }
        Err(err) => {
            println!("HARNESS_SELF_TEST_FAIL {err}");
            1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn harness_begin_session(
    ui_view: *mut c_void,
    content_kind: i32,
    action_kind: i32,
    multiline: bool,
) -> i32 {
    let Some(ptr) = NonNull::new(ui_view) else {
        println!("HARNESS_BEGIN_FAIL null ui_view");
        return 1;
    };
    let content_type = match content_kind {
        1 => ContentType::Password,
        2 => ContentType::Number,
        3 => ContentType::Phone,
        4 => ContentType::Email,
        5 => ContentType::Uri,
        _ => ContentType::Text,
    };
    let action = match action_kind {
        0 => ImeAction::None,
        2 => ImeAction::Go,
        3 => ImeAction::Next,
        4 => ImeAction::Previous,
        5 => ImeAction::Search,
        6 => ImeAction::Send,
        _ => ImeAction::Done,
    };
    let config = EditorConfig::new()
        .content_type(content_type)
        .action(action)
        .multiline(multiline);
    let initial = EditorState::default();
    let handle = RawUiViewHandle { ui_view: ptr };
    match TextInputSession::begin(&handle, config, initial.clone()) {
        Ok(session) => {
            session.set_cursor_rect(Rect::new(20.0, 140.0, 22.0, 162.0));
            session.set_on_event(|| {
                if let Ok(mut guard) = LIVE.lock() {
                    guard.wake_count += 1;
                }
            });
            if let Ok(mut guard) = LIVE.lock() {
                guard.mirror = initial;
                guard.session = Some(session);
            }
            println!("HARNESS_BEGIN_OK content={content_type:?} action={action:?}");
            0
        }
        Err(err) => {
            println!("HARNESS_BEGIN_FAIL {err}");
            1
        }
    }
}

/// Drains events, verifies mirror sync, and returns the keyboard occlusion
/// height in integer points (0 if hidden).
#[unsafe(no_mangle)]
pub extern "C" fn harness_poll_keyboard_height() -> i32 {
    let Ok(mut guard) = LIVE.lock() else {
        return -1;
    };
    let Some(session) = guard.session.as_ref() else {
        return 0;
    };
    let events: Vec<InputEvent> = session.events().collect();
    let session_state = session.state();
    let kb = session.keyboard_frame();
    for ev in &events {
        println!("HARNESS_EVENT {ev:?}");
        guard.mirror.apply(ev);
    }
    if guard.mirror != session_state {
        println!(
            "HARNESS_MIRROR_MISMATCH mirror={:?} session={:?}",
            guard.mirror, session_state
        );
        return -2;
    }
    kb.occluded.map_or(0, |r| r.height().round() as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn harness_end_session() {
    if let Ok(mut guard) = LIVE.lock()
        && let Some(session) = guard.session.take()
    {
        session.end();
        println!("HARNESS_END_OK wake_count={}", guard.wake_count);
    }
}
