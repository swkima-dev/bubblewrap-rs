use std::process::{Command, Output};

/// Arguments that make the host's `/` the sandbox root (read-only). Without any mount, the
/// sandbox root is an empty directory and not even `/bin/sh` can be executed.
pub const HOST_ROOT: [&str; 3] = ["--ro-bind", "/", "/"];

/// Spawns the CLI as a separate process instead of calling the library
/// in-process. The test harness is multi-threaded, and forking it is only
/// safe until exec, which the sandbox setup code does not guarantee.
///
/// `HOST_ROOT` is prepended to `args`, so mounts in `args` are applied on top of it.
pub fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bubblewrap-cli"))
        .args(HOST_ROOT)
        .args(args)
        .output()
        .expect("failed to spawn bubblewrap-cli")
}

/// Formats the output for assertion messages.
pub fn describe(output: &Output) -> String {
    format!(
        "status: {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}
