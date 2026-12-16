use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate};

/// A signal listener that receives 'events' from the outside and runs the callback.
///
/// This is implemented using effects and normal rw signals. This should be used when it doesn't
/// make sense to think of it as 'storing' a value, like an `RwSignal` would typically be used for.
///
/// Copied/Cloned listeners refer to the same listener.
#[derive(Debug)]
pub struct Listener<T: 'static> {
    cx: Scope,
    val: RwSignal<Option<T>>,
}

impl<T: Clone + 'static> Listener<T> {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(cx: Scope, on_val: impl Fn(T) + 'static) -> Listener<T> {
        let val = cx.create_rw_signal(None);

        let listener = Listener { val, cx };
        listener.listen(on_val);

        listener
    }

    /// Construct a listener when you can't yet give it a callback.
    ///
    /// Call `listen` to set a callback.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_empty(cx: Scope) -> Listener<T> {
        let val = cx.create_rw_signal(None);
        Listener { val, cx }
    }

    pub fn scope(&self) -> Scope {
        self.cx
    }

    /// Listen for values sent to this listener.
    pub fn listen(self, on_val: impl Fn(T) + 'static) {
        self.listen_with(self.cx, on_val)
    }

    /// Listen for values sent to this listener.
    ///
    /// Allows creating the effect with a custom scope, letting it be disposed of.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn listen_with(self, cx: Scope, on_val: impl Fn(T) + 'static) {
        let val = self.val;

        cx.create_effect(move |_| {
            // TODO(minor): Signals could have a `take` method to avoid cloning.
            if let Some(cmd) = val.get() {
                on_val(cmd);
            }
        });
    }

    /// Send a value to the listener.
    pub fn send(&self, v: T) {
        self.val.set(Some(v));
        Effect::flush();
    }
}

impl<T: 'static> Copy for Listener<T> {}

impl<T: 'static> Clone for Listener<T> {
    fn clone(&self) -> Self {
        *self
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{Effect, Scope};

    use super::Listener;

    #[test]
    fn each_value_sent_in_a_batch_reaches_the_listener() {
        let got = Rc::new(RefCell::new(Vec::new()));
        let listener = Listener::new(Scope::new(), {
            let got = got.clone();
            move |v: u32| got.borrow_mut().push(v)
        });
        Effect::batch(|| {
            listener.send(1);
            listener.send(2);
        });
        assert_eq!(*got.borrow(), [1, 2]);
    }

    #[test]
    fn more_than_100_values_sent_in_one_batch_all_reach_the_listener() {
        let got = Rc::new(RefCell::new(Vec::new()));
        let listener = Listener::new(Scope::new(), {
            let got = got.clone();
            move |v: u32| got.borrow_mut().push(v)
        });
        Effect::batch(|| {
            for v in 0..150 {
                listener.send(v);
            }
        });
        assert_eq!(*got.borrow(), (0..150).collect::<Vec<_>>());
    }
}
