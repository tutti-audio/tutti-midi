//! Virtual ports over a MIDI system that the test plays.
//!
//! Publishing needs the process's main thread, which the default test harness never runs on, so
//! this target sets `harness = false` and runs its cases on `main()`. It answers `--list` and a
//! case name as libtest does.
//!
//! A wait is for an event, with a bound that only guards a hang.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod cases;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod reporting;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--list") {
        if !args.iter().any(|arg| arg == "--ignored") {
            for (name, _) in cases::ALL {
                println!("{name}: test");
            }
        }
        return;
    }
    let is_exact = args.iter().any(|arg| arg == "--exact");
    let filters: Vec<&str> = args
        .iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect();
    for (name, case) in cases::ALL {
        let is_chosen = filters.is_empty()
            || filters.iter().any(|filter| {
                if is_exact {
                    name == filter
                } else {
                    name.contains(filter)
                }
            });
        if is_chosen {
            case();
            println!("test {name} ... ok");
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn main() {}
