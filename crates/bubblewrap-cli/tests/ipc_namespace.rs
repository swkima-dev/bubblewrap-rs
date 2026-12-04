mod common;

use common::{describe, run};
use std::fs;

#[test]
fn ipc_namespace_is_unshared() {
    let host = fs::read_link("/proc/self/ns/ipc").expect("failed to read host namespace");
    let host = host.to_str().expect("namespace link is not UTF-8");

    let output = run(&[
        "--unshare-ipc",
        "--",
        "/bin/sh",
        "-c",
        r#"ns=$(/bin/readlink /proc/self/ns/ipc) && [ "$ns" != "$1" ]"#,
        "sh",
        host,
    ]);

    assert!(output.status.success(), "{}", describe(&output));
}
