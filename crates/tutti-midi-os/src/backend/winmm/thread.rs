//! The thread's body: it lists the ports, takes the outputs handed to it, and sends what they hold
//! when it is due.

use std::ops::ControlFlow;
use std::time::Duration;

use tutti_winmm::TimerWaiter;

use super::client::Shared;
use super::output::ThreadOutput;
use crate::Error;
use crate::custom::Context;

/// The thread's body.
///
/// # Errors
///
/// What ends the client: a wait of the timer that failed.
pub(super) fn run(
    context: &Context,
    shared: &Shared,
    mut waiter: TimerWaiter,
) -> Result<(), Error> {
    let mut ending = ThreadOutputs {
        shared,
        outputs: Vec::new(),
    };
    run_loop(context, shared, &mut waiter, &mut ending.outputs)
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

/// What [`run`] does with the timer, until the client is closed.
fn run_loop(
    context: &Context,
    shared: &Shared,
    waiter: &mut TimerWaiter,
    outputs: &mut Vec<ThreadOutput>,
) -> Result<(), Error> {
    let interval = context.settings().list_interval;
    let mut next_look = web_time::Instant::now();
    loop {
        if context.is_closed() {
            return Ok(());
        }
        let moment = web_time::Instant::now();
        outputs.extend(shared.take_outputs());
        if moment >= next_look {
            shared.look(context);
            next_look = moment.checked_add(interval).unwrap_or(moment);
        }
        let now = context.now();
        let mut wait = next_look.saturating_duration_since(moment);
        let mut at = 0;
        while at < outputs.len() {
            match outputs[at].poll(now, moment) {
                ControlFlow::Continue(hint) => {
                    if let Some(hint) = hint {
                        wait = wait.min(hint);
                    }
                    at += 1;
                }
                ControlFlow::Break(()) => {
                    outputs.swap_remove(at);
                }
            }
        }
        // Whether the time passed or the thread was woken, the next turn looks at everything.
        let _woken = waiter
            .wait_for(wait.max(Duration::from_micros(1)))
            .map_err(super::error::os)?;
    }
}
