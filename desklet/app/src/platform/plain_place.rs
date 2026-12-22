//! `place`, `reported_position` and `MoveDrag` where plain GTK is enough: Windows and macOS. Also compiled into the
//! tests on Linux, so a change that breaks it is seen there.

/// Put the window at `(x, y)`.
pub fn place(window: &gtk::ApplicationWindow, x: i32, y: i32) {
    use gtk::prelude::*;
    window.move_(x, y);
}

/// Where a configure event says the window is.
pub fn reported_position(event: &gtk::gdk::EventConfigure) -> Option<(i32, i32)> {
    Some(event.position())
}

/// A drag that moves the window (*Move*): it follows the pointer.
#[derive(Clone, Copy)]
pub struct MoveDrag {
    grab: (f64, f64),
    start: (i32, i32),
}

impl MoveDrag {
    pub fn begin(window: &gtk::ApplicationWindow, event: &gtk::gdk::EventButton) -> MoveDrag {
        use gtk::prelude::*;
        MoveDrag {
            grab: event.root(),
            start: window.position(),
        }
    }

    /// `None`: the configure events report the position.
    pub fn motion(&self, window: &gtk::ApplicationWindow, event: &gtk::gdk::EventMotion) -> Option<(i32, i32)> {
        use gtk::prelude::*;
        let (rx, ry) = event.root();
        window.move_(
            self.start.0 + (rx - self.grab.0).round() as i32,
            self.start.1 + (ry - self.grab.1).round() as i32,
        );
        None
    }

    pub fn end(&self, _: &gtk::ApplicationWindow, _: &gtk::gdk::EventButton) -> Option<(i32, i32)> {
        None
    }
}
