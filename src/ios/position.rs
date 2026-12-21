//! Custom `UITextPosition`, `UITextRange`, and `UITextSelectionRect`
//! subclasses carrying UTF-16 code-unit offsets for `UITextInput`.

#![allow(unsafe_code)]

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSObject, NSObjectProtocol};
use objc2_ui_kit::{NSWritingDirection, UITextPosition, UITextRange, UITextSelectionRect};

#[derive(Debug, Clone, Copy)]
pub(crate) struct PositionIvars {
    pub offset_u16: usize,
}

define_class!(
    // SAFETY:
    // - `UITextPosition` has no special subclassing invariants beyond being an
    //   opaque main-thread-only NSObject subclass.
    // - `IosTextPosition` does not implement `Drop`.
    #[unsafe(super(UITextPosition, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PositionIvars]
    #[derive(Debug)]
    pub(crate) struct IosTextPosition;

    unsafe impl NSObjectProtocol for IosTextPosition {}
);

impl IosTextPosition {
    pub(crate) fn new(mtm: MainThreadMarker, offset_u16: usize) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PositionIvars { offset_u16 });
        unsafe { msg_send![super(this), init] }
    }

    pub(crate) fn offset_u16(&self) -> usize {
        self.ivars().offset_u16
    }

    pub(crate) fn upcast(self_ret: Retained<Self>) -> Retained<UITextPosition> {
        Retained::into_super(self_ret)
    }

    pub(crate) fn offset_of(pos: &UITextPosition) -> Option<usize> {
        pos.downcast_ref::<Self>().map(Self::offset_u16)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RangeIvars {
    pub start_u16: usize,
    pub end_u16: usize,
}

define_class!(
    // SAFETY:
    // - `UITextRange` expects subclasses to override `isEmpty`, `start`, `end`.
    // - `IosTextRange` does not implement `Drop`.
    #[unsafe(super(UITextRange, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RangeIvars]
    #[derive(Debug)]
    pub(crate) struct IosTextRange;

    unsafe impl NSObjectProtocol for IosTextRange {}

    impl IosTextRange {
        #[unsafe(method(isEmpty))]
        fn __is_empty(&self) -> bool {
            self.ivars().start_u16 == self.ivars().end_u16
        }

        #[unsafe(method_id(start))]
        fn __start(&self) -> Retained<UITextPosition> {
            let mtm = MainThreadMarker::from(self);
            IosTextPosition::upcast(IosTextPosition::new(mtm, self.ivars().start_u16))
        }

        #[unsafe(method_id(end))]
        fn __end(&self) -> Retained<UITextPosition> {
            let mtm = MainThreadMarker::from(self);
            IosTextPosition::upcast(IosTextPosition::new(mtm, self.ivars().end_u16))
        }
    }
);

impl IosTextRange {
    pub(crate) fn new(mtm: MainThreadMarker, start_u16: usize, end_u16: usize) -> Retained<Self> {
        let (a, b) = (start_u16.min(end_u16), start_u16.max(end_u16));
        let this = Self::alloc(mtm).set_ivars(RangeIvars {
            start_u16: a,
            end_u16: b,
        });
        unsafe { msg_send![super(this), init] }
    }

    pub(crate) fn upcast(self_ret: Retained<Self>) -> Retained<UITextRange> {
        Retained::into_super(self_ret)
    }

    pub(crate) fn bounds_of(range: &UITextRange) -> Option<(usize, usize)> {
        range
            .downcast_ref::<Self>()
            .map(|r| (r.ivars().start_u16, r.ivars().end_u16))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SelectionRectIvars {
    pub rect: CGRect,
}

define_class!(
    // SAFETY:
    // - `UITextSelectionRect` expects subclasses to override `rect`,
    //   `writingDirection`, `containsStart`, `containsEnd`, and `isVertical`.
    // - `IosTextSelectionRect` does not implement `Drop`.
    #[unsafe(super(UITextSelectionRect, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SelectionRectIvars]
    #[derive(Debug)]
    pub(crate) struct IosTextSelectionRect;

    unsafe impl NSObjectProtocol for IosTextSelectionRect {}

    impl IosTextSelectionRect {
        #[unsafe(method(rect))]
        fn __rect(&self) -> CGRect {
            self.ivars().rect
        }

        #[unsafe(method(writingDirection))]
        fn __writing_direction(&self) -> NSWritingDirection {
            NSWritingDirection::LeftToRight
        }

        #[unsafe(method(containsStart))]
        fn __contains_start(&self) -> bool {
            true
        }

        #[unsafe(method(containsEnd))]
        fn __contains_end(&self) -> bool {
            true
        }

        #[unsafe(method(isVertical))]
        fn __is_vertical(&self) -> bool {
            false
        }
    }
);

impl IosTextSelectionRect {
    pub(crate) fn new(mtm: MainThreadMarker, rect: CGRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SelectionRectIvars { rect });
        unsafe { msg_send![super(this), init] }
    }

    pub(crate) fn upcast(self_ret: Retained<Self>) -> Retained<UITextSelectionRect> {
        Retained::into_super(self_ret)
    }
}
