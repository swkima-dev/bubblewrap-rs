use std::{
    ffi::OsString,
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::{ExitCode, ExitStatus},
};

use bubblewrap::builder::Command;
use clap::{
    ArgMatches, CommandFactory, FromArgMatches, Parser,
    error::{Error, ErrorKind},
    parser::ValueSource,
};

#[derive(Parser, Debug)]
#[command(version, about, long_about = None, trailing_var_arg = true)]
struct Args {
    /// Ensures child process (COMMAND) dies when bwrap's parent dies. Kills
    /// (SIGKILL) all bwrap sandbox processes in sequence from parent to child
    /// including COMMAND process when bwrap or bwrap's parent dies. See
    /// prctl, PR_SET_PDEATHSIG.
    #[arg(long, action = clap::ArgAction::SetTrue)]
    die_with_parent: bool,

    /// Create a new user namespace
    /// This option is retained for compatibility, but a new user namespace is created even if it is not specified.
    /// If you wish to use the current user namespace, you should explicitly specify the `share_user` option.
    #[arg(long, action = clap::ArgAction::SetTrue)]
    unshare_user: bool,

    #[arg(long, action = clap::ArgAction::SetTrue)]
    share_user: bool,

    /// Create a new ipc namespace
    #[arg(long, action = clap::ArgAction::SetTrue)]
    unshare_ipc: bool,

    /// Create a new pid namespace
    #[arg(long, action = clap::ArgAction::SetTrue)]
    unshare_pid: bool,

    /// Create a new network namespace
    #[arg(long, action = clap::ArgAction::SetTrue)]
    unshare_net: bool,

    /// Create a new uts namespace
    #[arg(long, action = clap::ArgAction::SetTrue)]
    unshare_uts: bool,

    // Use a custom user id in the sandbox
    #[arg(long, value_name = "UID")]
    uid: Option<u32>,

    // Use a custom group id in the sandbox
    #[arg(long, value_name = "GID")]
    gid: Option<u32>,

    /// Change directory to DIR
    #[arg(long, value_name = "DIR")]
    chdir: Option<String>,

    /// Bind mount the host path SRC readonly on DEST
    #[arg(long, num_args = 2, value_names = ["SRC", "DEST"])]
    ro_bind: Vec<PathBuf>,

    /// Mount new tmpfs on DEST. If the previous option was --perms, it sets
    /// the mode of the tmpfs. Otherwise, the tmpfs has mode 0755.
    #[arg(long, value_name = "DEST")]
    tmpfs: Vec<PathBuf>,

    /// Bind mount the host path SRC on DEST
    #[arg(long, num_args = 2, value_names = ["SRC", "DEST"])]
    bind: Vec<PathBuf>,

    /// Mount new procfs on DEST
    #[arg(long, value_name = "DEST")]
    proc: Vec<PathBuf>,

    /// Set permissions of the next argument (currently only --tmpfs) to
    /// OCTAL, e.g. 0700
    #[arg(long, value_name = "OCTAL", value_parser = parse_perms)]
    perms: Vec<u32>,

    /// Create a directory at DEST. If the directory already exists, its
    /// permissions are unmodified, ignoring --perms (use --chmod if the
    /// permissions of an existing directory need to be changed). If the
    /// directory is newly created and the previous option was --perms, it
    /// sets the mode of the directory. Otherwise, newly-created directories
    /// have mode 0755.
    #[arg(long, value_name = "DEST")]
    dir: Option<String>,

    /// Remount the path DEST as readonly. It works only on the specified
    /// mount point, without changing any other mount point under the
    /// specified path
    #[arg(long, value_name = "DEST")]
    remount_ro: Option<String>,

    /// The program to be executed, including command-line arguments.
    #[arg(required = true, allow_hyphen_values = true)]
    command: Vec<OsString>,
}

enum MountArg {
    Bind {
        source: PathBuf,
        dest: PathBuf,
        read_only: bool,
    },
    Tmpfs(PathBuf),
    Proc(PathBuf),
    Perms(u32),
}

fn parse_perms(value: &str) -> Result<u32, String> {
    u32::from_str_radix(value, 8)
        .ok()
        .filter(|perms| *perms <= 0o7777)
        .ok_or_else(|| "--perms takes an octal argument <= 07777".to_string())
}

fn mount_args_in_command_line_order(args: &Args, matches: &ArgMatches) -> Vec<MountArg> {
    let indices = |id: &str| matches.indices_of(id).into_iter().flatten();
    let mut ordered: Vec<(usize, MountArg)> = Vec::new();

    for (id, values, read_only) in [
        ("bind", &args.bind, false),
        ("ro_bind", &args.ro_bind, true),
    ] {
        for (index, pair) in indices(id).step_by(2).zip(values.as_chunks::<2>().0) {
            let bind = MountArg::Bind {
                source: pair[0].clone(),
                dest: pair[1].clone(),
                read_only,
            };
            ordered.push((index, bind));
        }
    }
    for (index, dest) in indices("tmpfs").zip(&args.tmpfs) {
        ordered.push((index, MountArg::Tmpfs(dest.clone())));
    }
    for (index, dest) in indices("proc").zip(&args.proc) {
        ordered.push((index, MountArg::Proc(dest.clone())));
    }
    for (index, perms) in indices("perms").zip(&args.perms) {
        ordered.push((index, MountArg::Perms(*perms)));
    }

    ordered.sort_by_key(|(index, _)| *index);
    ordered.into_iter().map(|(_, arg)| arg).collect()
}

fn validate_perms(matches: &ArgMatches) -> Result<(), Error> {
    for index in matches.indices_of("perms").into_iter().flatten() {
        if next_arg_id(matches, index) != Some("tmpfs") {
            return Err(Args::command().error(
                ErrorKind::ArgumentConflict,
                "--perms must be followed by an option that creates a file",
            ));
        }
    }
    Ok(())
}

fn next_arg_id(matches: &ArgMatches, index: usize) -> Option<&str> {
    matches
        .ids()
        .map(|id| id.as_str())
        .filter(|id| matches.value_source(id) == Some(ValueSource::CommandLine))
        .filter_map(|id| {
            let next = matches.indices_of(id)?.find(|&i| i > index)?;
            Some((next, id))
        })
        .min_by_key(|(next, _)| *next)
        .map(|(_, id)| id)
}

fn main() -> ExitCode {
    let matches = Args::command().get_matches();
    let args = Args::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    validate_perms(&matches).unwrap_or_else(|e| e.exit());
    println!("{:#?}", args);

    let mut command = Command::new(args.command[0].clone());
    command.args(args.command[1..].to_vec());

    if let Some(uid) = args.uid {
        command.internal_uid(uid);
    }

    if let Some(gid) = args.gid {
        command.internal_gid(gid);
    }

    if args.share_user {
        command.share_user();
    }

    if args.unshare_ipc {
        command.unshare_ipc();
    }

    if args.unshare_uts {
        command.unshare_uts();
    }

    if args.unshare_pid {
        command.unshare_pid();
    }

    let mut perms = None;
    for arg in mount_args_in_command_line_order(&args, &matches) {
        match arg {
            MountArg::Bind {
                source,
                dest,
                read_only,
            } => {
                command.bind(source, dest, read_only);
            }
            MountArg::Tmpfs(dest) => {
                match perms.take() {
                    Some(perms) => command.tmpfs_with_perms(dest, perms),
                    None => command.tmpfs(dest),
                };
            }
            MountArg::Proc(dest) => {
                command.proc(dest);
            }
            MountArg::Perms(value) => perms = Some(value),
        }
    }

    let exit_status = command
        .exec()
        .unwrap_or(ExitStatus::from_raw(255 << 8))
        .code();

    match exit_status {
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => ExitCode::FAILURE,
    }
}
