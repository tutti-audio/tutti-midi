//! [`PageTimer`]: what calls the step in a web page, where no thread can start. It is the page's
//! own `setTimeout`.

use crate::RefCounted;
use std::cell::RefCell;

use js_sys::{Function, Reflect};
use tutti_midi_os::Client;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_time::Instant;

use super::{Connections, NextStep, StepState};

/// The timer of the steps. Empty before they start, and again once all ports are closed, so that
/// nothing keeps itself alive then.
#[derive(Default)]
pub(super) struct PageTimer(RefCell<Option<Stepping>>);

struct Stepping {
    /// The client and what the steps keep. Empty while a step is running.
    step_input: Option<(RefCounted<Client>, StepState)>,
    on_timer: Closure<dyn FnMut()>,
    /// The timer that is set.
    timeout: Option<Timeout>,
    /// Kept until all ports are closed: a client that has failed keeps no hook, which else
    /// would, and a timer must not outlive what it calls.
    _connections: RefCounted<Connections>,
}

/// A timer that is set when all is dropped is one that was woken during the last step.
impl Drop for Stepping {
    fn drop(&mut self) {
        clear(self.timeout.take());
    }
}

struct Timeout {
    /// What `setTimeout` returned: a number in a page, an object under node.
    id: JsValue,
    due_at: Instant,
}

/// Returns a function of the global object, which a page and node both have.
fn global_function(name: &str) -> Function {
    Reflect::get(&js_sys::global(), &JsValue::from_str(name))
        .ok()
        .and_then(|function| function.dyn_into::<Function>().ok())
        .expect("a page and node have timers")
}

fn clear(timeout: Option<Timeout>) {
    if let Some(timeout) = timeout {
        global_function("clearTimeout")
            .call1(&js_sys::global(), &timeout.id)
            .expect("clearTimeout does not throw");
    }
}

impl PageTimer {
    /// Sets the timer for a step at `time`, unless one that is as early is set.
    pub(super) fn step_at(&self, time: Instant) {
        let mut stepping = self.0.borrow_mut();
        let Some(stepping) = stepping.as_mut() else {
            return;
        };
        if stepping
            .timeout
            .as_ref()
            .is_some_and(|set| set.due_at <= time)
        {
            return;
        }
        clear(stepping.timeout.take());
        // Rounded up, so that the step finds it due.
        let wait = time.saturating_duration_since(Instant::now());
        let milliseconds = (wait.as_secs_f64() * 1000.0).ceil();
        let id = global_function("setTimeout")
            .call2(
                &js_sys::global(),
                stepping.on_timer.as_ref(),
                &JsValue::from_f64(milliseconds),
            )
            .expect("setTimeout does not throw");
        stepping.timeout = Some(Timeout { id, due_at: time });
    }
}

impl Connections {
    /// Lets the timer of the page open and close ports from here on.
    pub(crate) fn start_page_steps(self: &RefCounted<Self>, client: RefCounted<Client>) {
        let connections = RefCounted::downgrade(self);
        let on_timer = Closure::new(move || {
            if let Some(connections) = connections.upgrade() {
                connections.step_on_timer();
            }
        });
        *self.page_timer.0.borrow_mut() = Some(Stepping {
            step_input: Some((client, StepState::default())),
            on_timer,
            timeout: None,
            _connections: RefCounted::clone(self),
        });
        self.wake();
    }

    fn step_on_timer(&self) {
        // Nothing is borrowed during the step, as it calls what wakes.
        let step_input = self
            .page_timer
            .0
            .borrow_mut()
            .as_mut()
            .and_then(|stepping| {
                stepping.timeout = None;
                stepping.step_input.take()
            });
        let Some((client, mut state)) = step_input else {
            return;
        };
        let next_step = self.step(&client, &mut state, Instant::now);
        if next_step == NextStep::Closed {
            // Nothing is borrowed while it is dropped.
            let stepping = self.page_timer.0.borrow_mut().take();
            drop(stepping);
            return;
        }
        if let Some(stepping) = self.page_timer.0.borrow_mut().as_mut() {
            stepping.step_input = Some((client, state));
        }
        if let NextStep::At(time) = next_step {
            self.page_timer.step_at(time);
        }
    }
}
