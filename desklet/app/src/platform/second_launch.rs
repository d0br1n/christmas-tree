//! Hand a second launch, seen on a listener thread, to the GTK thread.

use std::cell::RefCell;
use std::rc::Rc;

thread_local!(static CALLBACK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) });

/// What a second launch does. Call on the GTK thread.
pub fn set(f: Rc<dyn Fn()>) {
    CALLBACK.with(|c| *c.borrow_mut() = Some(f));
}

/// From any thread: run the callback on the GTK thread.
pub fn post() {
    glib::idle_add_once(|| {
        if let Some(f) = CALLBACK.with(|c| c.borrow().clone()) {
            f();
        }
    });
}
