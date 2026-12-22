//! The thread's body: it lists the ports, takes the outputs handed to it, and sends what they hold
//! when it is due.

use std::ops::ControlFlow;
use std::time::Duration;

use super::client::Shared;
use super::output::ThreadOutput;
use super::pause::Pause;
use crate::custom::Context;

/// The thread's body, until the client is closed.
pub(super) fn run(context: &Context, shared: &Shared) {
    let mut ending = ThreadOutputs {
        shared,
        outputs: Vec::new(),
    };
    run_loop(context, shared, &mut ending.outputs);
}

/// The outputs the thread owns, and what happens to them however it ends: nothing is handed to the
/// thread any more, and what it holds is let go. An output that is let go discards what it holds,
/// counts it lost, closes its port and answers the handle that waits for it, so a thread that
/// panicked leaves none waiting.
struct ThreadOutputs<'a> {
    shared: &'a Shared,
    outputs: Vec<ThreadOutput>,
}

impl Drop for ThreadOutputs<'_> {
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.outputs));
        drop(self.shared.end_pending());
    }
}

/// What [`run`] does with its outputs, until the client is closed.
fn run_loop(context: &Context, shared: &Shared, outputs: &mut Vec<ThreadOutput>) {
    let interval = context.settings().list_interval;
    let mut next_look = web_time::Instant::now();
    loop {
        if context.is_closed() {
            return;
        }
        let moment = web_time::Instant::now();
        outputs.extend(shared.take_outputs());
        if moment >= next_look {
            shared.look(context);
            next_look = moment.checked_add(interval).unwrap_or(moment);
        }
        let now = context.now();
        let mut due: Option<Duration> = None;
        outputs.retain_mut(|output| match output.poll(now, moment) {
            ControlFlow::Continue(hint) => {
                if let Some(hint) = hint {
                    due = Some(due.map_or(hint, |due| due.min(hint)));
                }
                true
            }
            ControlFlow::Break(()) => false,
        });
        // Whether the time passed or the thread was woken, the next turn looks at everything.
        match Pause::new(due, next_look.saturating_duration_since(moment)) {
            Pause::Park(time) => std::thread::park_timeout(time),
            Pause::Sleep(time) => std::thread::sleep(time),
        }
    }
}
