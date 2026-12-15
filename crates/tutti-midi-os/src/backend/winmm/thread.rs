//! The thread's body: it lists the ports, takes the outputs handed to it, and sends what they hold
//! when it is due.

use std::time::Duration;

use super::client::{Platform, ThreadState};
use super::output::{ThreadOutput, Turn};
use crate::Error;
use crate::core::Core;

/// The thread's body.
///
/// # Errors
///
/// What ends the client: a wait of the timer that failed.
pub(super) fn run(core: &Core, parts: ThreadState) -> Result<(), Error> {
    let (platform, mut waiter) = parts.into_parts();
    let mut ending = Shutdown {
        platform: &platform,
        outputs: Vec::new(),
    };
    serve(core, &platform, &mut waiter, &mut ending.outputs)
}

/// The outputs the thread owns, and what happens to them however it ends: nothing is handed to the
/// thread any more, and what it holds is let go. An output that is let go discards what it holds,
/// counts it lost, closes its port and answers the handle that waits for it, so a thread that
/// panicked leaves none waiting.
struct Shutdown<'a> {
    platform: &'a Platform,
    outputs: Vec<ThreadOutput>,
}

impl Drop for Shutdown<'_> {
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.outputs));
        drop(self.platform.stop_handover());
    }
}

/// What [`run`] does with the timer, until the client is closed.
fn serve(
    core: &Core,
    platform: &Platform,
    waiter: &mut tutti_winmm::TimerWaiter,
    outputs: &mut Vec<ThreadOutput>,
) -> Result<(), Error> {
    let interval = core.settings.watch_interval;
    let mut next_look = web_time::Instant::now();
    loop {
        if core.is_closed() {
            return Ok(());
        }
        let moment = web_time::Instant::now();
        outputs.extend(platform.take_outputs());
        let mut delivered = false;
        if moment >= next_look {
            delivered |= platform.look(core);
            next_look = moment.checked_add(interval).unwrap_or(moment);
        }
        let now = core.clock.now();
        let mut wait = next_look.saturating_duration_since(moment);
        let mut at = 0;
        while at < outputs.len() {
            match outputs[at].serve(now, moment) {
                Turn::Wait(hint) => {
                    if let Some(hint) = hint {
                        wait = wait.min(hint);
                    }
                    at += 1;
                }
                Turn::Done { failed } => {
                    delivered |= failed;
                    outputs.swap_remove(at);
                }
            }
        }
        if delivered {
            core.notify();
        }
        // Whether the time passed or the thread was woken, the next turn looks at everything.
        let _woken = waiter
            .wait_for(wait.max(Duration::from_micros(1)))
            .map_err(super::error::os)?;
    }
}
