//! Hidden `UIView` subclass implementing UIKit's `UITextInput`, `UIKeyInput`,
//! and `UITextInputTraits` protocols, plus keyboard-frame notification
//! observers.

#![allow(unsafe_code)]

use std::cell::{OnceCell, RefCell};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use log::trace;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSArray, NSComparisonResult, NSDictionary, NSInteger, NSNotification, NSNotificationCenter,
    NSNumber, NSObject, NSObjectProtocol, NSRange, NSString, NSValue,
};
use objc2_ui_kit::{
    NSValueUIGeometryExtensions, NSWritingDirection, UIKeyInput,
    UIKeyboardAnimationDurationUserInfoKey, UIKeyboardAppearance,
    UIKeyboardDidChangeFrameNotification, UIKeyboardFrameEndUserInfoKey, UIKeyboardType,
    UIKeyboardWillChangeFrameNotification, UIKeyboardWillHideNotification, UIResponder,
    UIReturnKeyType, UITextAutocapitalizationType, UITextAutocorrectionType, UITextInput,
    UITextInputDelegate, UITextInputStringTokenizer, UITextInputTokenizer, UITextInputTraits,
    UITextLayoutDirection, UITextPosition, UITextRange, UITextSelectionRect, UITextSmartDashesType,
    UITextSmartInsertDeleteType, UITextSmartQuotesType, UITextSpellCheckingType,
    UITextStorageDirection, UIView,
};

use crate::types::{ContentType, ImeAction, KeyboardFrame, Rect};

use super::position::{IosTextPosition, IosTextRange, IosTextSelectionRect};
use super::session::{SessionShared, lock_editor};

pub(crate) struct ViewIvars {
    pub shared: Arc<SessionShared>,
    pub input_delegate: RefCell<Option<Weak<ProtocolObject<dyn UITextInputDelegate>>>>,
    pub marked_text_style:
        RefCell<Option<Retained<NSDictionary<objc2_foundation::NSAttributedStringKey, AnyObject>>>>,
    pub tokenizer: OnceCell<Retained<UITextInputStringTokenizer>>,
    pub observers_installed: std::cell::Cell<bool>,
}

define_class!(
    // SAFETY:
    // - `UIView` subclasses on the main thread may conform to `UITextInput`,
    //   `UIKeyInput`, and `UITextInputTraits`.
    // - `IosTextInputView` does not implement `Drop`; keyboard notification
    //   observers are explicitly unregistered in `detach_observers` before
    //   `removeFromSuperview`.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ViewIvars]
    pub(crate) struct IosTextInputView;

    unsafe impl NSObjectProtocol for IosTextInputView {}

    impl IosTextInputView {
        #[unsafe(method(canBecomeFirstResponder))]
        fn __can_become_first_responder(&self) -> bool {
            !self.ivars().shared.ending.load(Ordering::Acquire)
        }

        #[unsafe(method(resignFirstResponder))]
        fn __resign_first_responder(&self) -> bool {
            let resigned: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            trace!("IosTextInputView.resignFirstResponder -> {resigned}");
            if resigned && !self.ivars().shared.ending.load(Ordering::Acquire) {
                lock_editor(&self.ivars().shared).record_focus_lost();
                self.ivars().shared.notify_if_pending();
            }
            resigned
        }

        #[unsafe(method(keyboardFrameChanged:))]
        fn __keyboard_frame_changed(&self, notification: &NSNotification) {
            self.handle_keyboard_notification(notification, false);
        }

        #[unsafe(method(keyboardWillHide:))]
        fn __keyboard_will_hide(&self, notification: &NSNotification) {
            self.handle_keyboard_notification(notification, true);
        }
    }

    unsafe impl UITextInputTraits for IosTextInputView {
        #[unsafe(method(keyboardType))]
        fn __keyboard_type(&self) -> UIKeyboardType {
            match self.ivars().shared.config.content_type {
                ContentType::Text | ContentType::Password => UIKeyboardType::Default,
                ContentType::Number => UIKeyboardType::NumbersAndPunctuation,
                ContentType::Phone => UIKeyboardType::PhonePad,
                ContentType::Email => UIKeyboardType::EmailAddress,
                ContentType::Uri => UIKeyboardType::URL,
            }
        }

        #[unsafe(method(returnKeyType))]
        fn __return_key_type(&self) -> UIReturnKeyType {
            match self.ivars().shared.config.action {
                ImeAction::None | ImeAction::Previous => UIReturnKeyType::Default,
                ImeAction::Done => UIReturnKeyType::Done,
                ImeAction::Go => UIReturnKeyType::Go,
                ImeAction::Next => UIReturnKeyType::Next,
                ImeAction::Search => UIReturnKeyType::Search,
                ImeAction::Send => UIReturnKeyType::Send,
            }
        }

        #[unsafe(method(autocapitalizationType))]
        fn __autocapitalization_type(&self) -> UITextAutocapitalizationType {
            match self.ivars().shared.config.content_type {
                ContentType::Text => UITextAutocapitalizationType::Sentences,
                ContentType::Password
                | ContentType::Number
                | ContentType::Phone
                | ContentType::Email
                | ContentType::Uri => UITextAutocapitalizationType::None,
            }
        }

        #[unsafe(method(autocorrectionType))]
        fn __autocorrection_type(&self) -> UITextAutocorrectionType {
            if self.ivars().shared.config.content_type == ContentType::Password
                || !self.ivars().shared.config.autocorrect
            {
                UITextAutocorrectionType::No
            } else {
                UITextAutocorrectionType::Yes
            }
        }

        #[unsafe(method(spellCheckingType))]
        fn __spell_checking_type(&self) -> UITextSpellCheckingType {
            if self.ivars().shared.config.content_type == ContentType::Password
                || !self.ivars().shared.config.autocorrect
            {
                UITextSpellCheckingType::No
            } else {
                UITextSpellCheckingType::Yes
            }
        }

        #[unsafe(method(smartQuotesType))]
        fn __smart_quotes_type(&self) -> UITextSmartQuotesType {
            if self.ivars().shared.config.content_type == ContentType::Text
                && self.ivars().shared.config.autocorrect
            {
                UITextSmartQuotesType::Default
            } else {
                UITextSmartQuotesType::No
            }
        }

        #[unsafe(method(smartDashesType))]
        fn __smart_dashes_type(&self) -> UITextSmartDashesType {
            if self.ivars().shared.config.content_type == ContentType::Text
                && self.ivars().shared.config.autocorrect
            {
                UITextSmartDashesType::Default
            } else {
                UITextSmartDashesType::No
            }
        }

        #[unsafe(method(smartInsertDeleteType))]
        fn __smart_insert_delete_type(&self) -> UITextSmartInsertDeleteType {
            if self.ivars().shared.config.content_type == ContentType::Text
                && self.ivars().shared.config.autocorrect
            {
                UITextSmartInsertDeleteType::Default
            } else {
                UITextSmartInsertDeleteType::No
            }
        }

        #[unsafe(method(isSecureTextEntry))]
        fn __is_secure_text_entry(&self) -> bool {
            self.ivars().shared.config.content_type == ContentType::Password
        }

        #[unsafe(method(keyboardAppearance))]
        fn __keyboard_appearance(&self) -> UIKeyboardAppearance {
            UIKeyboardAppearance::Default
        }

        #[unsafe(method(enablesReturnKeyAutomatically))]
        fn __enables_return_key_automatically(&self) -> bool {
            false
        }
    }

    unsafe impl UIKeyInput for IosTextInputView {
        #[unsafe(method(hasText))]
        fn __has_text(&self) -> bool {
            lock_editor(&self.ivars().shared).has_text()
        }

        #[unsafe(method(insertText:))]
        fn __insert_text(&self, text: &NSString) {
            let s = text.to_string();
            trace!("UIKeyInput.insertText({s:?})");
            lock_editor(&self.ivars().shared).insert_text(&s);
            self.ivars().shared.notify_if_pending();
        }

        #[unsafe(method(deleteBackward))]
        fn __delete_backward(&self) {
            trace!("UIKeyInput.deleteBackward()");
            lock_editor(&self.ivars().shared).delete_backward();
            self.ivars().shared.notify_if_pending();
        }
    }

    unsafe impl UITextInput for IosTextInputView {
        #[unsafe(method_id(textInRange:))]
        fn __text_in_range(&self, range: &UITextRange) -> Option<Retained<NSString>> {
            IosTextRange::bounds_of(range).map(|(start, end)| {
                let text = lock_editor(&self.ivars().shared).text_in_utf16_range(start, end);
                NSString::from_str(&text)
            })
        }

        #[unsafe(method(replaceRange:withText:))]
        fn __replace_range_with_text(&self, range: &UITextRange, text: &NSString) {
            let Some((start, end)) = IosTextRange::bounds_of(range) else {
                return;
            };
            let replacement = text.to_string();
            trace!("UITextInput.replaceRange({start}..{end}, {replacement:?})");
            lock_editor(&self.ivars().shared).replace_utf16_range(start, end, &replacement);
            self.ivars().shared.notify_if_pending();
        }

        #[unsafe(method_id(selectedTextRange))]
        fn __selected_text_range(&self) -> Option<Retained<UITextRange>> {
            let mtm = MainThreadMarker::from(self);
            let sel = lock_editor(&self.ivars().shared).selected_utf16_range();
            Some(IosTextRange::upcast(IosTextRange::new(
                mtm, sel.start, sel.end,
            )))
        }

        #[unsafe(method(setSelectedTextRange:))]
        fn __set_selected_text_range(&self, selected_text_range: Option<&UITextRange>) {
            let Some(range) = selected_text_range else {
                return;
            };
            let Some((start, end)) = IosTextRange::bounds_of(range) else {
                return;
            };
            trace!("UITextInput.setSelectedTextRange({start}..{end})");
            lock_editor(&self.ivars().shared).set_selected_utf16_range(start, end);
            self.ivars().shared.notify_if_pending();
        }

        #[unsafe(method_id(markedTextRange))]
        fn __marked_text_range(&self) -> Option<Retained<UITextRange>> {
            let mtm = MainThreadMarker::from(self);
            lock_editor(&self.ivars().shared)
                .marked_utf16_range()
                .map(|marked| {
                    IosTextRange::upcast(IosTextRange::new(mtm, marked.start, marked.end))
                })
        }

        #[unsafe(method_id(markedTextStyle))]
        fn __marked_text_style(
            &self,
        ) -> Option<Retained<NSDictionary<objc2_foundation::NSAttributedStringKey, AnyObject>>> {
            self.ivars().marked_text_style.borrow().clone()
        }

        #[unsafe(method(setMarkedTextStyle:))]
        fn __set_marked_text_style(
            &self,
            marked_text_style: Option<
                &NSDictionary<objc2_foundation::NSAttributedStringKey, AnyObject>,
            >,
        ) {
            *self.ivars().marked_text_style.borrow_mut() = marked_text_style.map(Message::retain);
        }

        #[unsafe(method(setMarkedText:selectedRange:))]
        fn __set_marked_text_selected_range(
            &self,
            marked_text: Option<&NSString>,
            selected_range: NSRange,
        ) {
            let text = marked_text.map(NSString::to_string);
            trace!(
                "UITextInput.setMarkedText({text:?}, {}+{})",
                selected_range.location, selected_range.length
            );
            lock_editor(&self.ivars().shared).set_marked_text(
                text.as_deref(),
                selected_range.location,
                selected_range.length,
            );
            self.ivars().shared.notify_if_pending();
        }

        #[unsafe(method(unmarkText))]
        fn __unmark_text(&self) {
            trace!("UITextInput.unmarkText()");
            lock_editor(&self.ivars().shared).unmark_text();
            self.ivars().shared.notify_if_pending();
        }

        #[unsafe(method_id(beginningOfDocument))]
        fn __beginning_of_document(&self) -> Retained<UITextPosition> {
            let mtm = MainThreadMarker::from(self);
            IosTextPosition::upcast(IosTextPosition::new(mtm, 0))
        }

        #[unsafe(method_id(endOfDocument))]
        fn __end_of_document(&self) -> Retained<UITextPosition> {
            let mtm = MainThreadMarker::from(self);
            let len = lock_editor(&self.ivars().shared).document_utf16_len();
            IosTextPosition::upcast(IosTextPosition::new(mtm, len))
        }

        #[unsafe(method_id(textRangeFromPosition:toPosition:))]
        fn __text_range_from_position_to_position(
            &self,
            from_position: &UITextPosition,
            to_position: &UITextPosition,
        ) -> Option<Retained<UITextRange>> {
            let mtm = MainThreadMarker::from(self);
            (|| {
                let a = IosTextPosition::offset_of(from_position)?;
                let b = IosTextPosition::offset_of(to_position)?;
                Some(IosTextRange::upcast(IosTextRange::new(mtm, a, b)))
            })()
        }

        #[unsafe(method_id(positionFromPosition:offset:))]
        fn __position_from_position_offset(
            &self,
            position: &UITextPosition,
            offset: NSInteger,
        ) -> Option<Retained<UITextPosition>> {
            let mtm = MainThreadMarker::from(self);
            (|| {
                let base = IosTextPosition::offset_of(position)?;
                let next = lock_editor(&self.ivars().shared).offset_position(base, offset)?;
                Some(IosTextPosition::upcast(IosTextPosition::new(mtm, next)))
            })()
        }

        #[unsafe(method_id(positionFromPosition:inDirection:offset:))]
        fn __position_from_position_in_direction_offset(
            &self,
            position: &UITextPosition,
            direction: UITextLayoutDirection,
            offset: NSInteger,
        ) -> Option<Retained<UITextPosition>> {
            let mtm = MainThreadMarker::from(self);
            (|| {
                let base = IosTextPosition::offset_of(position)?;
                let signed = match direction {
                    UITextLayoutDirection::Left | UITextLayoutDirection::Up => {
                        offset.checked_neg()?
                    }
                    _ => offset,
                };
                let next = lock_editor(&self.ivars().shared).offset_position(base, signed)?;
                Some(IosTextPosition::upcast(IosTextPosition::new(mtm, next)))
            })()
        }

        #[unsafe(method(comparePosition:toPosition:))]
        fn __compare_position_to_position(
            &self,
            position: &UITextPosition,
            other: &UITextPosition,
        ) -> NSComparisonResult {
            let a = IosTextPosition::offset_of(position).unwrap_or(0);
            let b = IosTextPosition::offset_of(other).unwrap_or(0);
            NSComparisonResult::from(a.cmp(&b))
        }

        #[unsafe(method(offsetFromPosition:toPosition:))]
        fn __offset_from_position_to_position(
            &self,
            from: &UITextPosition,
            to_position: &UITextPosition,
        ) -> NSInteger {
            let a = IosTextPosition::offset_of(from).unwrap_or(0);
            let b = IosTextPosition::offset_of(to_position).unwrap_or(0);
            let diff = i128::try_from(b).unwrap_or(0) - i128::try_from(a).unwrap_or(0);
            NSInteger::try_from(diff).unwrap_or(if diff < 0 {
                NSInteger::MIN
            } else {
                NSInteger::MAX
            })
        }

        #[unsafe(method_id(inputDelegate))]
        fn __input_delegate(&self) -> Option<Retained<ProtocolObject<dyn UITextInputDelegate>>> {
            self.ivars()
                .input_delegate
                .borrow()
                .as_ref()
                .and_then(Weak::load)
        }

        #[unsafe(method(setInputDelegate:))]
        fn __set_input_delegate(
            &self,
            input_delegate: Option<&ProtocolObject<dyn UITextInputDelegate>>,
        ) {
            *self.ivars().input_delegate.borrow_mut() = input_delegate.map(Weak::new);
        }

        #[unsafe(method_id(tokenizer))]
        fn __tokenizer(&self) -> Retained<ProtocolObject<dyn UITextInputTokenizer>> {
            let mtm = MainThreadMarker::from(self);
            let tok = self.ivars().tokenizer.get_or_init(|| {
                let responder: &UIResponder = self;
                unsafe {
                    UITextInputStringTokenizer::initWithTextInput(
                        UITextInputStringTokenizer::alloc(mtm),
                        responder,
                    )
                }
            });
            ProtocolObject::from_retained(tok.clone())
        }

        #[unsafe(method_id(positionWithinRange:farthestInDirection:))]
        fn __position_within_range_farthest_in_direction(
            &self,
            range: &UITextRange,
            direction: UITextLayoutDirection,
        ) -> Option<Retained<UITextPosition>> {
            let mtm = MainThreadMarker::from(self);
            IosTextRange::bounds_of(range).map(|(start, end)| {
                let pos = match direction {
                    UITextLayoutDirection::Left | UITextLayoutDirection::Up => start,
                    _ => end,
                };
                IosTextPosition::upcast(IosTextPosition::new(mtm, pos))
            })
        }

        #[unsafe(method_id(characterRangeByExtendingPosition:inDirection:))]
        fn __character_range_by_extending_position_in_direction(
            &self,
            position: &UITextPosition,
            direction: UITextLayoutDirection,
        ) -> Option<Retained<UITextRange>> {
            let mtm = MainThreadMarker::from(self);
            IosTextPosition::offset_of(position).map(|pos| {
                let len = lock_editor(&self.ivars().shared).document_utf16_len();
                let (a, b) = match direction {
                    UITextLayoutDirection::Left | UITextLayoutDirection::Up => (0, pos),
                    _ => (pos, len),
                };
                IosTextRange::upcast(IosTextRange::new(mtm, a, b))
            })
        }

        #[unsafe(method(baseWritingDirectionForPosition:inDirection:))]
        fn __base_writing_direction_for_position_in_direction(
            &self,
            _position: &UITextPosition,
            _direction: UITextStorageDirection,
        ) -> NSWritingDirection {
            NSWritingDirection::Natural
        }

        #[unsafe(method(setBaseWritingDirection:forRange:))]
        fn __set_base_writing_direction_for_range(
            &self,
            _writing_direction: NSWritingDirection,
            _range: &UITextRange,
        ) {
        }

        #[unsafe(method(firstRectForRange:))]
        fn __first_rect_for_range(&self, _range: &UITextRange) -> CGRect {
            self.current_caret_cgrect()
        }

        #[unsafe(method(caretRectForPosition:))]
        fn __caret_rect_for_position(&self, _position: &UITextPosition) -> CGRect {
            self.current_caret_cgrect()
        }

        #[unsafe(method_id(selectionRectsForRange:))]
        fn __selection_rects_for_range(
            &self,
            range: &UITextRange,
        ) -> Retained<NSArray<UITextSelectionRect>> {
            let mtm = MainThreadMarker::from(self);
            if range.isEmpty() {
                NSArray::new()
            } else {
                let rect = self.current_caret_cgrect();
                let item = IosTextSelectionRect::upcast(IosTextSelectionRect::new(mtm, rect));
                NSArray::from_retained_slice(&[item])
            }
        }

        #[unsafe(method_id(closestPositionToPoint:))]
        fn __closest_position_to_point(&self, _point: CGPoint) -> Option<Retained<UITextPosition>> {
            let mtm = MainThreadMarker::from(self);
            let end = lock_editor(&self.ivars().shared).selected_utf16_range().end;
            Some(IosTextPosition::upcast(IosTextPosition::new(mtm, end)))
        }

        #[unsafe(method_id(closestPositionToPoint:withinRange:))]
        fn __closest_position_to_point_within_range(
            &self,
            _point: CGPoint,
            range: &UITextRange,
        ) -> Option<Retained<UITextPosition>> {
            let mtm = MainThreadMarker::from(self);
            IosTextRange::bounds_of(range)
                .map(|(_, end)| IosTextPosition::upcast(IosTextPosition::new(mtm, end)))
        }

        #[unsafe(method_id(characterRangeAtPoint:))]
        fn __character_range_at_point(&self, _point: CGPoint) -> Option<Retained<UITextRange>> {
            None
        }
    }
);

impl IosTextInputView {
    pub(crate) fn new(mtm: MainThreadMarker, shared: Arc<SessionShared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ViewIvars {
            shared,
            input_delegate: RefCell::new(None),
            marked_text_style: RefCell::new(None),
            tokenizer: OnceCell::new(),
            observers_installed: std::cell::Cell::new(false),
        });
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0));
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // Keep the hidden input view visually invisible and completely
        // transparent to hit-testing while staying non-hidden (`isHidden == false`)
        // so UIKit allows `becomeFirstResponder` and CJK candidate positioning.
        view.setAlpha(0.0);
        view.setOpaque(false);
        view.setUserInteractionEnabled(false);
        view
    }

    pub(crate) fn install_keyboard_observers(&self) {
        if self.ivars().observers_installed.replace(true) {
            return;
        }
        let center = NSNotificationCenter::defaultCenter();
        unsafe {
            center.addObserver_selector_name_object(
                self,
                sel!(keyboardFrameChanged:),
                Some(UIKeyboardWillChangeFrameNotification),
                None,
            );
            center.addObserver_selector_name_object(
                self,
                sel!(keyboardFrameChanged:),
                Some(UIKeyboardDidChangeFrameNotification),
                None,
            );
            center.addObserver_selector_name_object(
                self,
                sel!(keyboardWillHide:),
                Some(UIKeyboardWillHideNotification),
                None,
            );
        }
    }

    pub(crate) fn detach_keyboard_observers(&self) {
        if !self.ivars().observers_installed.replace(false) {
            return;
        }
        let center = NSNotificationCenter::defaultCenter();
        unsafe {
            center.removeObserver(self);
        }
    }

    /// Notifies UIKit's `inputDelegate` around an app-side `EditorState` change.
    pub(crate) fn notify_external_change<F>(
        &self,
        text_changed: bool,
        selection_changed: bool,
        f: F,
    ) where
        F: FnOnce(),
    {
        let delegate = self
            .ivars()
            .input_delegate
            .borrow()
            .as_ref()
            .and_then(Weak::load);
        let proto: &ProtocolObject<dyn UITextInput> = ProtocolObject::from_ref(self);
        if let Some(d) = &delegate {
            if text_changed {
                d.textWillChange(Some(proto));
            }
            if selection_changed {
                d.selectionWillChange(Some(proto));
            }
        }
        f();
        if let Some(d) = &delegate {
            if selection_changed {
                d.selectionDidChange(Some(proto));
            }
            if text_changed {
                d.textDidChange(Some(proto));
            }
        }
    }

    fn current_caret_cgrect(&self) -> CGRect {
        let rect = *self
            .ivars()
            .shared
            .cursor_rect
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let r = rect.unwrap_or_else(|| Rect::new(0.0, 0.0, 2.0, 20.0));
        CGRect::new(
            CGPoint::new(f64::from(r.left), f64::from(r.top)),
            CGSize::new(
                f64::from(r.width().max(1.0)),
                f64::from(r.height().max(1.0)),
            ),
        )
    }

    fn handle_keyboard_notification(&self, notification: &NSNotification, hiding: bool) {
        let user_info = notification.userInfo();
        let duration = user_info
            .as_ref()
            .and_then(|info| unsafe { info.objectForKey(UIKeyboardAnimationDurationUserInfoKey) })
            .and_then(|obj| obj.downcast::<NSNumber>().ok())
            .map_or(0.0, |n| n.doubleValue());

        let occluded = if hiding {
            None
        } else {
            self.extract_occluded_rect(user_info.as_deref())
        };

        let frame = KeyboardFrame {
            occluded,
            animation_duration_secs: duration,
        };
        trace!("UIKeyboard notification (hiding={hiding}) -> {frame:?}");
        if lock_editor(&self.ivars().shared).record_keyboard_frame(frame) {
            self.ivars().shared.notify_if_pending();
        }
    }

    fn extract_occluded_rect(
        &self,
        user_info: Option<&NSDictionary<AnyObject, AnyObject>>,
    ) -> Option<Rect> {
        let info = user_info?;
        let val_obj = unsafe { info.objectForKey(UIKeyboardFrameEndUserInfoKey)? };
        let value = val_obj.downcast::<NSValue>().ok()?;
        let screen_rect = unsafe { value.CGRectValue() };

        // Convert screen coordinates into our superview's (the host UIView's)
        // logical point coordinate space and intersect with its bounds.
        let host = self.superview()?;
        let local = host.convertRect_fromView(screen_rect, None);
        let bounds = host.bounds();

        let left = local.origin.x.max(bounds.origin.x);
        let top = local.origin.y.max(bounds.origin.y);
        let right = (local.origin.x + local.size.width).min(bounds.origin.x + bounds.size.width);
        let bottom = (local.origin.y + local.size.height).min(bounds.origin.y + bounds.size.height);

        if right - left > 0.5 && bottom - top > 0.5 {
            #[allow(clippy::cast_possible_truncation)]
            Some(Rect::new(
                left as f32,
                top as f32,
                right as f32,
                bottom as f32,
            ))
        } else {
            None
        }
    }
}
