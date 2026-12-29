//! Published ports, used through connections.
//!
//! Publishing needs the process's main thread, which the default test harness never runs on, so
//! this target sets `harness = false` and runs its cases on `main()`. It answers `--list`,
//! `--ignored` and a case name as libtest does.
//!
//! The cases of `both_systems` run over a MIDI system that the test plays. Each is also an ignored
//! case, `on_this_system::...`, over the MIDI system of the computer, with a copy of this program
//! as the other program that uses the port:
//!
//! ```text
//! cargo test -p tutti-midi-connection --test virtual_port -- --ignored
//! ```
//!
//! That makes real ports, so it is run only where that is wanted: macOS or Linux.
//!
//! A wait is for an event, with a bound that only guards a hang.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod both_systems;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod other_program;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod reporting;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod support;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod test_system;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--other-program") {
        other_program::run(&args[1]);
        return;
    }
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let is_exact = has("--exact");
    let filters: Vec<&str> = args
        .iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect();
    let is_chosen = |name: &str| {
        filters.is_empty()
            || filters.iter().any(|filter| {
                if is_exact {
                    name == *filter
                } else {
                    name.contains(filter)
                }
            })
    };
    let on_this_system: Vec<String> = both_systems::ALL
        .iter()
        .map(|(name, _)| format!("on_this_system::{name}"))
        .collect();
    let simulated = both_systems::ALL
        .iter()
        .map(|&(name, case)| (name, Run::Simulated(case)))
        .chain(
            test_system::ALL
                .iter()
                .map(|&(name, case)| (name, Run::Alone(case))),
        );
    let real = on_this_system
        .iter()
        .zip(both_systems::ALL)
        .map(|(name, &(_, case))| (name.as_str(), Run::Real(case)));

    let is_listing = has("--list");
    let cases: Vec<(&str, Run)> = if has("--ignored") {
        real.collect()
    } else if has("--include-ignored") {
        simulated.chain(real).collect()
    } else {
        simulated.collect()
    };
    let chosen: Vec<_> = cases.iter().filter(|(name, _)| is_chosen(name)).collect();
    let real_count = chosen
        .iter()
        .filter(|(_, run)| matches!(run, Run::Real(_)))
        .count();
    for (name, run) in &chosen {
        if is_listing {
            println!("{name}: test");
            continue;
        }
        match run {
            Run::Simulated(case) => case(&mut other_program::Simulated::new()),
            Run::Alone(case) => case(),
            // A process has one client of the system at a time on macOS, so one of several
            // real cases gets a process of its own.
            Run::Real(_) if real_count > 1 => other_program::run_case_alone(name),
            Run::Real(case) => case(&mut other_program::Real::new()),
        }
        println!("test {name} ... ok");
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
enum Run {
    Simulated(both_systems::Case),
    Alone(fn()),
    Real(both_systems::Case),
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn main() {}
