use std::{
    io::Result,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
};

use nix::{
    fcntl::{OFlag, open},
    mount::{MntFlags, MsFlags, mount, umount2},
    sys::stat::Mode,
    unistd::{chdir, fchdir, mkdir, pivot_root},
};

pub fn setup_mount() -> Result<()> {
    let base_path = Path::new("/tmp");

    mount(
        None::<&str>,
        Path::new("/"),
        None::<&str>,
        MsFlags::MS_SILENT | MsFlags::MS_SLAVE | MsFlags::MS_REC,
        None::<&str>,
    )?;

    mount(
        Some("tmpfs"),
        base_path,
        Some("tmpfs"),
        MsFlags::MS_NODEV | MsFlags::MS_NOSUID,
        None::<&str>,
    )?;

    // While the original bubblewrap performs a `chdir` here, this project does not, for the sake of readability.

    let new_root = base_path.join("newroot");
    mkdir(&new_root, Mode::from_bits_truncate(0o755))?;
    mount(
        Some(&new_root),
        &new_root,
        None::<&str>,
        MsFlags::MS_SILENT | MsFlags::MS_MGC_VAL | MsFlags::MS_BIND | MsFlags::MS_REC,
        None::<&str>,
    )?;

    let old_root = base_path.join("oldroot");
    mkdir(&old_root, Mode::from_bits_truncate(0o755))?;

    pivot_root(base_path, &old_root)?;
    chdir("/")?;

    mkdir("proc", Mode::from_bits_truncate(0o755))?;
    mount(
        Some("oldroot/proc"),
        "proc",
        None::<&str>,
        MsFlags::MS_SILENT | MsFlags::MS_BIND | MsFlags::MS_REC,
        None::<&str>,
    )?;

    setup_newroot();

    close_ops_fd();

    mount(
        Some("oldroot"),
        "oldroot",
        None::<&str>,
        MsFlags::MS_SILENT | MsFlags::MS_REC | MsFlags::MS_PRIVATE,
        None::<&str>,
    )?;

    umount2("oldroot", MntFlags::MNT_DETACH)?;

    {
        let tmp_dir_fd = unsafe {
            OwnedFd::from_raw_fd(open(
                "/",
                OFlag::O_DIRECTORY | OFlag::O_RDONLY,
                Mode::empty(),
            )?)
        };
        chdir("/newroot")?;
        pivot_root(".", ".")?;

        fchdir(tmp_dir_fd.as_raw_fd())?;

        umount2(".", MntFlags::MNT_DETACH)?;
        chdir("/")?;
    }

    Ok(())
}

fn setup_newroot() {
    unimplemented!();
}

fn close_ops_fd() {
    unimplemented!();
}
