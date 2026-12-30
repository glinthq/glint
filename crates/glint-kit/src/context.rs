//! What a component tells the parts inside it, however deep they are: React's context. GPUI hands
//! nothing down but the style of the text.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

thread_local! {
    /// What the elements around the one that is drawn now have said, the innermost last. The
    /// interface is drawn in one thread, and each element takes back what it said.
    static SAID: RefCell<Vec<(TypeId, Rc<dyn Any>)>> = const { RefCell::new(Vec::new()) };
}

/// Says `value` to everything in `child`.
pub(crate) fn provide<T: 'static>(value: Rc<T>, child: impl IntoElement) -> Provide {
    Provide {
        kind: TypeId::of::<T>(),
        value,
        child: child.into_any_element(),
    }
}

/// Whoever hears it is on a surface that has a ground of its own: `in-data-[slot=card-content]`,
/// `in-data-[slot=popover-content]`.
pub(crate) struct OnSurface;

/// What the nearest element around said of the kind `T`. To be asked as an element is made or
/// drawn, not in a listener.
pub(crate) fn current<T: 'static>() -> Option<Rc<T>> {
    let value = SAID.with_borrow(|said| {
        said.iter()
            .rev()
            .find(|(kind, _)| *kind == TypeId::of::<T>())
            .map(|(_, value)| value.clone())
    });
    value.and_then(|value| value.downcast().ok())
}

/// An element that is as its child, which hears a value ([`provide`]).
pub(crate) struct Provide {
    kind: TypeId,
    value: Rc<dyn Any>,
    child: AnyElement,
}

/// Takes the last word back, also when drawing panics.
struct Said;

impl Drop for Said {
    fn drop(&mut self) {
        SAID.with_borrow_mut(Vec::pop);
    }
}

impl Provide {
    fn say(&self) -> Said {
        SAID.with_borrow_mut(|said| said.push((self.kind, self.value.clone())));
        Said
    }
}

impl Element for Provide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let _said = self.say();
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let _said = self.say();
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let _said = self.say();
        self.child.paint(window, cx);
    }
}
