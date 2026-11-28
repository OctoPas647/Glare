//! Containing failures: a bug in one part of Glare (a search provider, the icon loader, one
//! window message) is caught where it happens. The panic hook still writes a crash report
//! (it asks `area()` where it happened), but the rest of Glare keeps running.
//! Platform-free; release builds use `panic = "unwind"` so this works there too.

use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static AREAS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f`; a panic inside becomes `None` instead of ending the thread (or Glare).
pub fn guarded<R>(area: &'static str, f: impl FnOnce() -> R) -> Option<R> {
    let _ = AREAS.try_with(|a| a.borrow_mut().push(area));
    let r = catch_unwind(AssertUnwindSafe(f));
    let _ = AREAS.try_with(|a| a.borrow_mut().pop());
    r.ok()
}

/// The innermost guarded area on this thread, if any (asked by the panic hook).
pub fn area() -> Option<&'static str> {
    AREAS.try_with(|a| a.try_borrow().ok().and_then(|v| v.last().copied())).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_and_tracks_area() {
        assert_eq!(area(), None);
        assert_eq!(guarded("ok", || 5), Some(5));
        let seen = guarded("outer", || {
            let inner = guarded("inner", area);
            (area(), inner)
        });
        assert_eq!(seen, Some((Some("outer"), Some(Some("inner")))));
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r: Option<()> = guarded("provider:files", || panic!("boom"));
        std::panic::set_hook(prev);
        assert_eq!(r, None);
        assert_eq!(area(), None); // popped even after a panic
    }
}
