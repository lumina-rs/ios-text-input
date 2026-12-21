//! Synchronous main-thread dispatch for UIKit calls.
//!
//! UIKit's `UIView`, `UIResponder`, and `UITextInputDelegate` methods are
//! main-thread-only. When the caller is already on the iOS main thread (normal
//! for `winit` and UIKit apps), `run_on_main` runs inline with zero dispatch
//! overhead; when called from a worker/render thread, it executes synchronously
//! on `DispatchQueue::main()`.

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;

/// Runs `f` synchronously on the iOS main thread, supplying a
/// [`MainThreadMarker`] witness.
pub(crate) fn run_on_main<R, F>(f: F) -> R
where
    R: Send,
    F: FnOnce(MainThreadMarker) -> R + Send,
{
    if let Some(mtm) = MainThreadMarker::new() {
        return f(mtm);
    }

    let mut result: Option<R> = None;
    let result_slot = &mut result;
    let mut work = Some(f);
    DispatchQueue::main().exec_sync(|| {
        // SAFETY: `DispatchQueue::main()` always runs its closure on the main
        // thread, so `MainThreadMarker::new_unchecked` is sound here.
        #[allow(unsafe_code)]
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        if let Some(f) = work.take() {
            *result_slot = Some(f(mtm));
        }
    });
    // `exec_sync` always executes its closure exactly once before returning.
    #[allow(clippy::expect_used)]
    result.expect("DispatchQueue::main().exec_sync must run its closure")
}
