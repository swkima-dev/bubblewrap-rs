mod common;

use common::{describe, run};

#[test]
fn repeated_mount_options_are_applied_in_order() {
    // The binds must come after the tmpfs; otherwise the tmpfs would hide them.
    let output = run(&[
        "--tmpfs",
        "/mnt",
        "--bind",
        "/etc",
        "/mnt/a",
        "--ro-bind",
        "/usr",
        "/mnt/b",
        "--bind",
        "/etc",
        "/mnt/c",
        "/bin/sh",
        "-c",
        "[ -d /mnt/a/ssl ] && [ -d /mnt/b/bin ] && [ -d /mnt/c/ssl ]",
    ]);

    assert!(output.status.success(), "{}", describe(&output));
}

#[test]
fn ro_bind_is_read_only() {
    let output = run(&[
        "--tmpfs",
        "/mnt",
        "--ro-bind",
        "/etc",
        "/mnt/etc",
        "/bin/sh",
        "-c",
        // stderr is closed because /dev/null cannot be opened without --dev, and a failed
        // redirection would make the test pass for the wrong reason.
        "! /usr/bin/touch /mnt/etc/.bwrap-rs-test 2>&-",
    ]);

    assert!(output.status.success(), "{}", describe(&output));
}

#[test]
fn perms_applies_only_to_the_next_tmpfs() {
    let output = run(&[
        "--tmpfs",
        "/mnt",
        "--perms",
        "1777",
        "--tmpfs",
        "/mnt/x",
        "--tmpfs",
        "/mnt/y",
        "/bin/sh",
        "-c",
        r#"[ "$(/usr/bin/stat -c %a /mnt/x)" = 1777 ] && [ "$(/usr/bin/stat -c %a /mnt/y)" = 755 ]"#,
    ]);

    assert!(output.status.success(), "{}", describe(&output));
}

#[test]
fn perms_not_followed_by_tmpfs_is_rejected() {
    for args in [
        &[
            "--perms",
            "0700",
            "--unshare-pid",
            "--tmpfs",
            "/mnt",
            "/bin/true",
        ][..],
        &[
            "--perms",
            "0700",
            "--perms",
            "0700",
            "--tmpfs",
            "/mnt",
            "/bin/true",
        ][..],
        &["--tmpfs", "/mnt", "--perms", "0700", "/bin/true"][..],
    ] {
        let output = run(args);
        assert!(!output.status.success(), "{args:?}\n{}", describe(&output));
    }
}

#[test]
fn proc_is_mounted() {
    let output = run(&[
        "--unshare-pid",
        "--proc",
        "/proc",
        "/bin/sh",
        "-c",
        r#"[ "$(/usr/bin/stat -f -c %T /proc)" = proc ] && [ -e /proc/1 ]"#,
    ]);

    assert!(output.status.success(), "{}", describe(&output));
}
