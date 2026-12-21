//! Text-input sessions: attach the hidden `IosTextInputView` to the caller's
//! `UIView` handle, become first responder, observe keyboard frame changes, and
//! stream deterministic [`InputEvent`]s.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use log::{error, trace};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::NSString;
use objc2_ui_kit::{UIKeyInput, UITextInput, UITextInputTokenizer, UIView};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::Error;
use crate::editor::Editor;
use crate::types::{EditorConfig, EditorState, InputEvent, KeyboardFrame, Rect};

use super::main_thread::run_on_main;
use super::view::IosTextInputView;

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

/// Thread-safe state shared between [`TextInputSession`] and the main-thread
/// `IosTextInputView`.
pub(crate) struct SessionShared {
    pub id: u64,
    pub editor: Mutex<Editor>,
    pub config: EditorConfig,
    pub cursor_rect: Mutex<Option<Rect>>,
    pub on_event: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    pub ending: AtomicBool,
}

impl SessionShared {
    /// Invokes the registered wake callback if events are queued. Releases all
    /// internal locks before calling the user closure.
    pub(crate) fn notify_if_pending(&self) {
        if !lock_editor(self).has_pending_events() {
            return;
        }
        let cb = self
            .on_event
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(cb) = cb {
            cb();
        }
    }
}

pub(crate) fn lock_editor(shared: &SessionShared) -> MutexGuard<'_, Editor> {
    shared.editor.lock().unwrap_or_else(|e| e.into_inner())
}

/// Active session guard (stores the active session ID across threads so a
/// second `begin` returns `Error::SessionActive`).
static ACTIVE_ID: AtomicU64 = AtomicU64::new(0);

// Main-thread-only storage for the live `IosTextInputView`. Keeping the
// `Retained<IosTextInputView>` here guarantees it is never touched off the main
// thread and needs zero `unsafe impl Send/Sync`.
thread_local! {
    static ACTIVE_VIEW: RefCell<Option<(u64, Retained<IosTextInputView>)>> =
        const { RefCell::new(None) };
}

/// Sends a raw `UIView` pointer across the `run_on_main` closure boundary.
///
/// # Safety
/// The caller must guarantee the `UIView` pointer remains valid until
/// `run_on_main` returns (which is synchronous on the caller's stack frame).
struct SendUiViewPtr(*mut UIView);

unsafe impl Send for SendUiViewPtr {}

/// One iOS text-editing session: hidden `UITextInput` view attached to the host
/// `UIView`, first responder active, software keyboard visible.
///
/// Sessions are exclusive: a second [`begin`](Self::begin) while one is live
/// returns [`Error::SessionActive`]. Dropping the session without calling
/// [`end`](Self::end) resigns first responder and detaches the hidden view.
pub struct TextInputSession {
    shared: Arc<SessionShared>,
    ended: bool,
}

impl TextInputSession {
    /// Attaches a hidden `UITextInput` view to `window`'s `UIView`, installs
    /// keyboard-frame observers, and calls `becomeFirstResponder` to present
    /// the iOS soft keyboard configured per `config`, editing `initial`.
    ///
    /// May be called from any thread; UIKit work runs synchronously on the iOS
    /// main thread (inline when already on the main thread).
    pub fn begin(
        window: &impl HasWindowHandle,
        config: EditorConfig,
        initial: EditorState,
    ) -> Result<Self, Error> {
        let handle = window
            .window_handle()
            .map_err(|e| Error::InvalidWindowHandle(e.to_string()))?;
        let ui_view_ptr = match handle.as_raw() {
            RawWindowHandle::UiKit(uikit) => uikit.ui_view.as_ptr().cast::<UIView>(),
            other => {
                return Err(Error::InvalidWindowHandle(format!(
                    "expected RawWindowHandle::UiKit, got {other:?}"
                )));
            }
        };

        let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        if ACTIVE_ID
            .compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(Error::SessionActive);
        }

        let shared = Arc::new(SessionShared {
            id,
            editor: Mutex::new(Editor::new(config.clone(), initial)),
            config,
            cursor_rect: Mutex::new(None),
            on_event: Mutex::new(None),
            ending: AtomicBool::new(false),
        });

        let send_ptr = SendUiViewPtr(ui_view_ptr);
        let shared_for_main = Arc::clone(&shared);
        let begin_result = run_on_main(move |mtm| {
            let ptr = send_ptr;
            // SAFETY: `window` is borrowed by `begin` for the entire duration
            // of this synchronous main-thread call, and `RawWindowHandle::UiKit`
            // guarantees `ui_view` points to a live `UIView`.
            let host_view = unsafe { &*ptr.0 };
            begin_on_main(mtm, host_view, shared_for_main)
        });

        if let Err(err) = begin_result {
            let _ = ACTIVE_ID.compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
            return Err(err);
        }

        Ok(Self {
            shared,
            ended: false,
        })
    }

    /// Drains the edit and keyboard-lifecycle events UIKit delivered since the
    /// last call, in emission order. Apply them to your mirror state with
    /// [`EditorState::apply`].
    pub fn events(&self) -> impl Iterator<Item = InputEvent> + use<> {
        lock_editor(&self.shared).drain_events().into_iter()
    }

    /// Returns a snapshot of the editor state UIKit currently sees.
    #[must_use]
    pub fn state(&self) -> EditorState {
        lock_editor(&self.shared).state().clone()
    }

    /// Returns the most recently reported software keyboard frame geometry.
    #[must_use]
    pub fn keyboard_frame(&self) -> KeyboardFrame {
        lock_editor(&self.shared).keyboard_frame()
    }

    /// Replaces the editor state after an app-side edit (undo, input filter,
    /// programmatic cursor move, or selection drag), bracketing the update with
    /// `UITextInputDelegate` `textWillChange`/`selectionWillChange` and
    /// `selectionDidChange`/`textDidChange` so QuickType and CJK candidate bars
    /// stay in sync.
    pub fn set_state(&self, state: EditorState) {
        let shared = Arc::clone(&self.shared);
        run_on_main(move |_mtm| {
            let view = active_view_for(shared.id);
            let Some(view) = view else {
                lock_editor(&shared).set_state(state);
                return;
            };
            let (text_changed, sel_changed) = {
                let ed = lock_editor(&shared);
                let mut normalized = state.clone();
                normalized.normalize();
                (
                    ed.state().text != normalized.text,
                    ed.state().selection != normalized.selection
                        || ed.state().compose_region != normalized.compose_region,
                )
            };
            if !text_changed && !sel_changed {
                return;
            }
            view.notify_external_change(text_changed, sel_changed, || {
                lock_editor(&shared).set_state(state);
            });
        });
    }

    /// Updates the caret rectangle in the host `UIView`'s logical point
    /// coordinate space. Returned by `caretRectForPosition:` and
    /// `firstRectForRange:` so iOS anchors CJK candidate windows and floating
    /// edit menus at the caret.
    pub fn set_cursor_rect(&self, rect: Rect) {
        *self
            .shared
            .cursor_rect
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(rect);
    }

    /// Registers a callback invoked whenever UIKit enqueues new
    /// [`InputEvent`]s (runs on the iOS main thread after releasing internal
    /// locks). Use this to wake a sleeping event loop (e.g.
    /// `winit::window::Window::request_redraw`).
    pub fn set_on_event(&self, callback: impl Fn() + Send + Sync + 'static) {
        *self
            .shared
            .on_event
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(callback));
    }

    /// Removes any wake callback previously registered with
    /// [`set_on_event`](Self::set_on_event).
    pub fn clear_on_event(&self) {
        *self
            .shared
            .on_event
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Resigns first responder, hides the soft keyboard, unregisters keyboard
    /// observers, and detaches the hidden input view.
    pub fn end(mut self) {
        self.end_inner();
    }

    fn end_inner(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        self.shared.ending.store(true, Ordering::Release);
        let id = self.shared.id;
        let _ = ACTIVE_ID.compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
        run_on_main(move |_mtm| {
            end_on_main(id);
        });
    }
}

impl fmt::Debug for TextInputSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextInputSession")
            .field("ended", &self.ended)
            .field("config", &self.shared.config)
            .finish_non_exhaustive()
    }
}

impl Drop for TextInputSession {
    fn drop(&mut self) {
        self.end_inner();
    }
}

fn active_view_for(id: u64) -> Option<Retained<IosTextInputView>> {
    ACTIVE_VIEW.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(active_id, _)| *active_id == id)
            .map(|(_, v)| v.clone())
    })
}

fn begin_on_main(
    mtm: MainThreadMarker,
    host_view: &UIView,
    shared: Arc<SessionShared>,
) -> Result<(), Error> {
    if host_view.window().is_none() {
        return Err(Error::ViewNotInWindow);
    }

    let view = IosTextInputView::new(mtm, Arc::clone(&shared));
    view.install_keyboard_observers();
    host_view.addSubview(&view);
    trace!("IosTextInputView attached to host UIView");

    let became = view.becomeFirstResponder();
    trace!("IosTextInputView.becomeFirstResponder -> {became}");
    if !became {
        view.detach_keyboard_observers();
        view.removeFromSuperview();
        return Err(Error::FirstResponderDeclined);
    }

    ACTIVE_VIEW.with(|slot| {
        *slot.borrow_mut() = Some((shared.id, view));
    });
    Ok(())
}

fn end_on_main(id: u64) {
    let view = ACTIVE_VIEW.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow
            .as_ref()
            .is_some_and(|(active_id, _)| *active_id == id)
        {
            borrow.take().map(|(_, v)| v)
        } else {
            None
        }
    });
    let Some(view) = view else {
        return;
    };
    let host = view.superview();
    view.detach_keyboard_observers();
    let was_first_responder = view.isFirstResponder();
    if was_first_responder {
        let resigned = view.resignFirstResponder();
        trace!("IosTextInputView.resignFirstResponder (end) -> {resigned}");
    }
    view.removeFromSuperview();
    // If the host `UIView` itself conforms to `UIKeyInput` and returns `true`
    // from `canBecomeFirstResponder` (notably `winit`'s `WinitView`), UIKit
    // automatically promotes it along the responder chain when our subview
    // resigns or detaches, leaving a fallback system keyboard stuck on screen.
    // Resign the host view and call `endEditing(true)` on it whenever this
    // session owned first responder so the keyboard dismisses cleanly without
    // disturbing an external native responder that already took focus.
    if was_first_responder && let Some(host) = &host {
        if host.isFirstResponder() {
            let resigned = host.resignFirstResponder();
            trace!("host UIView.resignFirstResponder (end) -> {resigned}");
        }
        let _ = host.endEditing(true);
    }
    trace!("IosTextInputView detached");
}

/// Runs an in-process UIKit round-trip smoke test against `window`: attaches a
/// live [`TextInputSession`], exercises `UIKeyInput` / `UITextInput` /
/// `UITextInputStringTokenizer` / `set_state` / `set_cursor_rect` / double-session
/// rejection via real Objective-C message dispatch, verifies the event mirror
/// stays byte-exact, and tears down cleanly.
pub fn self_test(window: &impl HasWindowHandle) -> Result<(), Error> {
    let wake_count = Arc::new(AtomicU64::new(0));
    let session = TextInputSession::begin(window, EditorConfig::new(), EditorState::default())?;
    let wake_clone = Arc::clone(&wake_count);
    session.set_on_event(move || {
        wake_clone.fetch_add(1, Ordering::Relaxed);
    });

    // Second concurrent session must fail with SessionActive.
    match TextInputSession::begin(window, EditorConfig::new(), EditorState::default()) {
        Err(Error::SessionActive) => {}
        Ok(other) => {
            other.end();
            return Err(Error::InvalidWindowHandle(
                "expected Error::SessionActive for concurrent session".into(),
            ));
        }
        Err(other) => return Err(other),
    }

    session.set_cursor_rect(Rect::new(24.0, 120.0, 2.0, 22.0));

    let id = session.shared.id;
    let mut mirror = EditorState::default();

    let objc_check: Result<(), String> = run_on_main(move |_mtm| {
        let Some(view) = active_view_for(id) else {
            return Err("active view missing after begin".into());
        };
        if !view.isFirstResponder() {
            return Err("IosTextInputView is not first responder".into());
        }
        if view.hasText() {
            return Err("empty session reported hasText() == true".into());
        }

        // Exercise UIKeyInput.insertText: & deleteBackward through ObjC dispatch.
        view.insertText(&NSString::from_str("Hello 👋🏽"));
        if !view.hasText() {
            return Err("hasText() stayed false after insertText".into());
        }
        view.deleteBackward(); // should delete full 👋🏽 cluster

        // Exercise UITextInput.setMarkedText:selectedRange: and unmarkText.
        view.setMarkedText_selectedRange(
            Some(&NSString::from_str("世界")),
            objc2_foundation::NSRange::new(2, 0),
        );
        let Some(marked) = view.markedTextRange() else {
            return Err("markedTextRange was nil while composing".into());
        };
        let marked_str = view
            .textInRange(&marked)
            .map(|s| s.to_string())
            .unwrap_or_default();
        if marked_str != "世界" {
            return Err(format!("markedTextRange text mismatch: {marked_str:?}"));
        }
        view.unmarkText();
        if view.markedTextRange().is_some() {
            return Err("markedTextRange did not clear after unmarkText".into());
        }

        // Verify out-of-bounds positionFromPosition:offset: returns nil
        // (required by UITextInputStringTokenizer).
        let begin = view.beginningOfDocument();
        let end = view.endOfDocument();
        if view.positionFromPosition_offset(&begin, -1).is_some() {
            return Err("positionFromPosition(-1) did not return nil".into());
        }
        if view.positionFromPosition_offset(&end, 1).is_some() {
            return Err("positionFromPosition(end+1) did not return nil".into());
        }

        // Exercise Apple's built-in UITextInputStringTokenizer against our view.
        let tok = view.tokenizer();
        let _ = tok.rangeEnclosingPosition_withGranularity_inDirection(
            &begin,
            objc2_ui_kit::UITextGranularity::Word,
            objc2_ui_kit::UITextStorageDirection::Forward.0,
        );

        // Verify caretRectForPosition: reflects set_cursor_rect.
        let caret = view.caretRectForPosition(&end);
        if (caret.origin.x - 24.0).abs() > 0.1 || (caret.origin.y - 120.0).abs() > 0.1 {
            return Err(format!("caretRectForPosition mismatch: {caret:?}"));
        }
        Ok(())
    });

    if let Err(msg) = objc_check {
        error!("ios-text-input self_test failed: {msg}");
        session.end();
        return Err(Error::InvalidWindowHandle(msg));
    }

    for ev in session.events() {
        mirror.apply(&ev);
    }
    let expected = "Hello 世界";
    if mirror.text != expected || mirror != session.state() {
        let detail = format!(
            "mirror mismatch: mirror={mirror:?}, session={:?}",
            session.state()
        );
        session.end();
        return Err(Error::InvalidWindowHandle(detail));
    }
    if wake_count.load(Ordering::Relaxed) == 0 {
        session.end();
        return Err(Error::InvalidWindowHandle(
            "set_on_event callback did not fire".into(),
        ));
    }

    // Verify app-side set_state round-trip through UITextInputDelegate.
    session.set_state(EditorState {
        text: "synced".into(),
        selection: 6..6,
        compose_region: None,
    });
    if session.state().text != "synced" {
        session.end();
        return Err(Error::InvalidWindowHandle(
            "set_state did not update session state".into(),
        ));
    }

    session.end();
    Ok(())
}
