use std::{
    io::Result,
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
    path::{Path, PathBuf},
};

use nix::{
    errno::Errno,
    fcntl::{OFlag, OpenHow, ResolveFlag, open, openat2},
    libc,
    mount::{MntFlags, MsFlags, mount, umount2},
    sys::stat::{Mode, SFlag, fstat, mkdirat},
    unistd::{chdir, fchdir, mkdir, pivot_root},
};

use crate::config::MountOperation;

pub fn setup_mount(mounts: &[MountOperation]) -> Result<()> {
    // Resolve bind sources before the staging tmpfs covers `/tmp` and the root changes.
    let mounts = canonicalize_bind_sources(mounts)?;

    enter_staging_root()?;

    setup_newroot(&mounts)?;

    detach_old_root()?;

    enter_new_root()?;

    Ok(())
}

fn canonicalize_bind_sources(mounts: &[MountOperation]) -> Result<Vec<MountOperation>> {
    let mut canonicalized_mounts: Vec<MountOperation> = Vec::new();
    for mount in mounts {
        match mount {
            MountOperation::Bind {
                source,
                dest,
                read_only,
            } => {
                canonicalized_mounts.push(MountOperation::Bind {
                    source: source.canonicalize()?,
                    dest: dest.clone(),
                    read_only: *read_only,
                });
            }
            _ => {
                canonicalized_mounts.push(mount.clone());
            }
        }
    }
    Ok(canonicalized_mounts)
}

fn enter_staging_root() -> Result<()> {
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

    Ok(())
}

fn setup_newroot(mounts: &[MountOperation]) -> Result<()> {
    let old_root = open_dir("/oldroot")?;

    for mount in mounts {
        // Re-opened for each operation: once something is mounted on `/` of the new root (e.g.
        // `--bind / /`), an fd opened earlier keeps referring to the directory underneath it.
        let new_root = open_dir("/newroot")?;
        apply_mount(mount, old_root.as_fd(), new_root.as_fd())?;
    }
    Ok(())
}

// Paths are resolved with `/oldroot` or `/newroot` as `/` so that absolute symlinks and `..` stay
// within that tree. The resolved fds are passed to mount(2) via `/proc/self/fd/N`, which is why
// `/proc` must be bind-mounted into the temporary root beforehand.
fn apply_mount(mount: &MountOperation, old_root: BorrowedFd, new_root: BorrowedFd) -> Result<()> {
    match mount {
        MountOperation::Bind {
            source,
            dest,
            read_only,
        } => mount_bind(old_root, new_root, source, dest, *read_only)?,
        MountOperation::Tmpfs { dest, mode } => mount_tmpfs(new_root, dest, *mode)?,
        MountOperation::Procfs { dest } => mount_proc(new_root, dest)?,
    }
    Ok(())
}

fn mount_bind(
    old_root: BorrowedFd,
    new_root: BorrowedFd,
    source: &Path,
    dest: &Path,
    read_only: bool,
) -> nix::Result<()> {
    let source = open_in(old_root, source, OFlag::O_PATH)?;
    let mut attr = MOUNT_ATTR_NODEV;
    if read_only {
        attr |= MOUNT_ATTR_RDONLY;
    }
    bind_fd_onto(source.as_fd(), new_root, dest, attr)
}

fn mount_tmpfs(new_root: BorrowedFd, dest: &Path, mode: Mode) -> nix::Result<()> {
    let target = ensure_dir(new_root, dest)?;
    let data = format!("mode={:o}", mode.bits() & 0o7777);
    mount(
        Some("tmpfs"),
        &fd_path(&target),
        Some("tmpfs"),
        MsFlags::MS_SILENT | MsFlags::MS_NOSUID | MsFlags::MS_NODEV,
        Some(data.as_str()),
    )
}

fn mount_proc(new_root: BorrowedFd, dest: &Path) -> nix::Result<()> {
    let target = ensure_dir(new_root, dest)?;
    mount(
        Some("proc"),
        &fd_path(&target),
        Some("proc"),
        MsFlags::MS_SILENT | MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC | MsFlags::MS_NODEV,
        None::<&str>,
    )?;

    // `target` refers to the directory underneath the new mount.
    let proc = open_in(new_root, dest, OFlag::O_PATH | OFlag::O_DIRECTORY)?;
    // Same as upstream: keep the sandbox from changing the host through these.
    for name in ["sys", "sysrq-trigger", "irq", "bus"] {
        let source = match open_in(proc.as_fd(), Path::new(name), OFlag::O_PATH) {
            Ok(fd) => fd,
            Err(Errno::ENOENT | Errno::EACCES) => continue,
            Err(e) => return Err(e),
        };
        bind_fd_onto(
            source.as_fd(),
            proc.as_fd(),
            Path::new(name),
            MOUNT_ATTR_RDONLY,
        )?;
    }
    Ok(())
}

// mount_setattr(2) is used instead of an `MS_REMOUNT | MS_BIND | MS_RDONLY` remount because the
// latter neither reaches submounts nor preserves the flags locked by the user namespace.
fn bind_fd_onto(source: BorrowedFd, root: BorrowedFd, dest: &Path, attr: u64) -> nix::Result<()> {
    let stat = fstat(source.as_raw_fd())?;
    let is_dir = SFlag::from_bits_truncate(stat.st_mode & SFlag::S_IFMT.bits()) == SFlag::S_IFDIR;
    let target = if is_dir {
        ensure_dir(root, dest)?
    } else {
        ensure_file(root, dest)?
    };

    mount(
        Some(&fd_path(&source)),
        &fd_path(&target),
        None::<&str>,
        MsFlags::MS_SILENT | MsFlags::MS_BIND | MsFlags::MS_REC,
        None::<&str>,
    )?;

    if attr != 0 {
        let mounted = open_in(root, dest, OFlag::O_PATH)?;
        mount_setattr(mounted.as_fd(), attr)?;
    }
    Ok(())
}

fn ensure_dir(root: BorrowedFd, path: &Path) -> nix::Result<OwnedFd> {
    let mut current = PathBuf::new();
    for component in relative(path).components() {
        current.push(component);
        match open_in(root, &current, OFlag::O_PATH | OFlag::O_DIRECTORY) {
            Ok(_) => continue,
            Err(Errno::ENOENT) => {
                // mkdirat(2) on the resolved parent, so that symlinks in the parent are also
                // resolved within `root`.
                let parent = open_in(
                    root,
                    current.parent().unwrap_or(Path::new("")),
                    OFlag::O_PATH | OFlag::O_DIRECTORY,
                )?;
                match mkdirat(
                    Some(parent.as_raw_fd()),
                    component.as_os_str(),
                    Mode::from_bits_truncate(0o755),
                ) {
                    Ok(()) | Err(Errno::EEXIST) => {}
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        }
    }
    open_in(root, path, OFlag::O_PATH | OFlag::O_DIRECTORY)
}

fn ensure_file(root: BorrowedFd, path: &Path) -> nix::Result<OwnedFd> {
    // Opening an existing FIFO or device without O_PATH could block or have side effects.
    match open_in(root, path, OFlag::O_PATH) {
        Err(Errno::ENOENT) => {}
        other => return other,
    }
    if let Some(parent) = relative(path).parent() {
        ensure_dir(root, parent)?;
    }
    let how = OpenHow::new()
        .flags(OFlag::O_CREAT | OFlag::O_WRONLY | OFlag::O_CLOEXEC)
        .mode(Mode::from_bits_truncate(0o444))
        .resolve(RESOLVE_FLAGS);
    let fd = openat2(root.as_raw_fd(), relative(path), how)?;
    drop(unsafe { OwnedFd::from_raw_fd(fd) });
    open_in(root, path, OFlag::O_PATH)
}

const RESOLVE_FLAGS: ResolveFlag =
    ResolveFlag::RESOLVE_IN_ROOT.union(ResolveFlag::RESOLVE_NO_MAGICLINKS);

fn open_in(root: BorrowedFd, path: &Path, flags: OFlag) -> nix::Result<OwnedFd> {
    let how = OpenHow::new()
        .flags(flags | OFlag::O_CLOEXEC)
        .resolve(RESOLVE_FLAGS);
    let fd = openat2(root.as_raw_fd(), relative(path), how)?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn open_dir(path: &str) -> nix::Result<OwnedFd> {
    let fd = open(
        path,
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn relative(path: &Path) -> &Path {
    let path = path.strip_prefix("/").unwrap_or(path);
    if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    }
}

fn fd_path(fd: &impl AsRawFd) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

// Not wrapped by nix 0.29.
const AT_RECURSIVE: libc::c_uint = 0x8000;
const MOUNT_ATTR_RDONLY: u64 = 0x0000_0001;
const MOUNT_ATTR_NODEV: u64 = 0x0000_0004;

#[repr(C)]
struct MountAttr {
    attr_set: u64,
    attr_clr: u64,
    propagation: u64,
    userns_fd: u64,
}

fn mount_setattr(fd: BorrowedFd, attr_set: u64) -> nix::Result<()> {
    let attr = MountAttr {
        attr_set,
        attr_clr: 0,
        propagation: 0,
        userns_fd: 0,
    };
    let ret = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH as libc::c_uint | AT_RECURSIVE,
            &attr as *const MountAttr,
            size_of::<MountAttr>(),
        )
    };
    Errno::result(ret).map(drop)
}

fn detach_old_root() -> Result<()> {
    mount(
        Some("oldroot"),
        "oldroot",
        None::<&str>,
        MsFlags::MS_SILENT | MsFlags::MS_REC | MsFlags::MS_PRIVATE,
        None::<&str>,
    )?;

    umount2("oldroot", MntFlags::MNT_DETACH)?;

    Ok(())
}

fn enter_new_root() -> Result<()> {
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

    Ok(())
}
