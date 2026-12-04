use crate::{
    config::{Config, MountOperation},
    sandbox::Sandbox,
};
use nix::sys::stat::Mode;
use std::{ffi::OsString, io::Result, path::Path, process::ExitStatus};

// Same as upstream bubblewrap when `--perms` is not given.
const DEFAULT_TMPFS_PERMS: u32 = 0o755;

pub struct Command {
    config: Config,
}

impl Command {
    pub fn new(program: OsString) -> Self {
        Self {
            config: Config::new(program),
        }
    }

    pub fn args(&mut self, args: Vec<OsString>) -> &mut Self {
        self.config.args(args);
        self
    }

    pub fn internal_uid(&mut self, uid: u32) -> &mut Self {
        self.config.internal_uid(uid);
        self
    }

    pub fn internal_gid(&mut self, gid: u32) -> &mut Self {
        self.config.internal_gid(gid);
        self
    }

    pub fn share_user(&mut self) -> &mut Self {
        self.config.share_user();
        self
    }

    pub fn unshare_pid(&mut self) -> &mut Self {
        self.config.unshare_pid();
        self
    }

    pub fn unshare_ipc(&mut self) -> &mut Self {
        self.config.unshare_ipc();
        self
    }

    pub fn unshare_uts(&mut self) -> &mut Self {
        self.config.unshare_uts();
        self
    }

    pub fn bind(
        &mut self,
        source: impl AsRef<Path>,
        dest: impl AsRef<Path>,
        read_only: bool,
    ) -> &mut Self {
        self.config.add_mount(MountOperation::Bind {
            source: source.as_ref().to_path_buf(),
            dest: dest.as_ref().to_path_buf(),
            read_only,
        });
        self
    }

    pub fn tmpfs(&mut self, dest: impl AsRef<Path>) -> &mut Self {
        self.tmpfs_with_perms(dest, DEFAULT_TMPFS_PERMS)
    }

    pub fn tmpfs_with_perms(&mut self, dest: impl AsRef<Path>, perms: u32) -> &mut Self {
        self.config.add_mount(MountOperation::Tmpfs {
            dest: dest.as_ref().to_path_buf(),
            mode: Mode::from_bits_truncate(perms),
        });
        self
    }

    pub fn proc(&mut self, dest: impl AsRef<Path>) -> &mut Self {
        self.config.add_mount(MountOperation::Procfs {
            dest: dest.as_ref().to_path_buf(),
        });
        self
    }

    pub fn exec(&self) -> Result<ExitStatus> {
        self.config_validate()?;

        let sandbox = Sandbox::new(self.config.clone());
        sandbox.create()
    }

    fn config_validate(&self) -> Result<()> {
        if self.config.share_user
            && (self.config.internal_uid.is_some() || self.config.internal_gid.is_some())
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "internal_uid/internal_gid cannot be set with share_user",
            ));
        }

        Ok(())
    }
}
