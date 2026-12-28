//! [`PageTimer`]: what calls the step in a web page, where no thread can start. It is the page's
//! own `setTimeout`.

use std::sync::Arc;
use std::sync::OnceLock;

use js_sys::{Function, Reflect};
use tutti_midi_os::Client;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_time::Instant;

use super::{Connections, NextStep, StepState};
use crate::page_local::PageLocal;

/// The timer of the steps, on the thread that started them; on another thread of a page it does
/// nothing. It keeps the client, whose hook keeps [`Connections`], which keeps this, until the step
/// that has closed all ports: that one drops the client, so that nothing keeps itself alive.
#[derive(Default)]
pub(super) struct PageTimer(OnceLock<PageLocal<TimedSteps>>);

struct TimedSteps {
    /// The client and what the steps keep. Empty while a step is running.
    client_and_state: Option<(Arc<PageLocal<Client>>, StepState)>,
    on_timer: Closure<dyn FnMut()>,
    /// The timer that is set.
    timeout: Option<Timeout>,
}

/// A timer must not outlive what it calls. One can be set when this is dropped: where the client
/// has failed, it keeps no hook, so the drop of `Ports` drops all.
impl Drop for TimedSteps {
    fn drop(&mut self) {
        clear_timeout(self.timeout.take());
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

fn clear_timeout(timeout: Option<Timeout>) {
    if let Some(timeout) = timeout {
        global_function("clearTimeout")
            .call1(&js_sys::global(), &timeout.id)
            .expect("clearTimeout does not throw");
    }
}

impl PageTimer {
    /// Sets the timer for a step at `time`, unless one that is as early is set.
    pub(super) fn step_at(&self, time: Instant) {
        if let Some(steps) = self.0.get() {
            steps.with_shared_mut(|steps| steps.set_timeout(time));
        }
    }
}

impl TimedSteps {
    fn set_timeout(&mut self, time: Instant) {
        if self.timeout.as_ref().is_some_and(|set| set.due_at <= time) {
            return;
        }
        clear_timeout(self.timeout.take());
        // Rounded up, so that the step finds it due.
        let wait = time.saturating_duration_since(Instant::now());
        let milliseconds = (wait.as_secs_f64() * 1000.0).ceil();
        let id = global_function("setTimeout")
            .call2(
                &js_sys::global(),
                self.on_timer.as_ref(),
                &JsValue::from_f64(milliseconds),
            )
            .expect("setTimeout does not throw");
        self.timeout = Some(Timeout { id, due_at: time });
    }
}

impl Connections {
    /// Lets the timer of the page open and close ports from here on.
    pub(crate) fn start_page_steps(self: &Arc<Self>, client: Arc<PageLocal<Client>>) {
        let connections = Arc::downgrade(self);
        let on_timer = Closure::new(move || {
            if let Some(connections) = connections.upgrade() {
                connections.step_on_timer();
            }
        });
        let steps = PageLocal::new(TimedSteps {
            client_and_state: Some((client, StepState::default())),
            on_timer,
            timeout: None,
        });
        // They are started once.
        let _ = self.page_timer.0.set(steps);
        self.wake();
    }

    fn step_on_timer(&self) {
        let Some(timer) = self.page_timer.0.get() else {
            return;
        };
        // Nothing is borrowed during the step, as it calls what wakes.
        let client_and_state = timer.with_shared_mut(|steps| {
            steps.timeout = None;
            steps.client_and_state.take()
        });
        let Some((client, mut state)) = client_and_state.flatten() else {
            return;
        };
        let Some(next_step) = client.with(|client| self.step(client, &mut state, Instant::now))
        else {
            return;
        };
        if next_step == NextStep::Closed {
            // The client goes with this return.
            return;
        }
        timer.with_shared_mut(|steps| steps.client_and_state = Some((client, state)));
        if let NextStep::At(time) = next_step {
            self.page_timer.step_at(time);
        }
    }
}
