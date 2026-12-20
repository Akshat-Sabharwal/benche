use crate::{
    store::{VERSION, check_version, private_dir, read_json, write_json},
    tree::{Identity, Manifest},
};
use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub(crate) struct GlobalConfig {
    pub version: u32,
    pub storage: Option<PathBuf>,
    #[serde(default)]
    pub cleanup: Option<Cleanup>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Cleanup {
    pub path: PathBuf,
    pub identity: Identity,
    pub expected: Manifest,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            version: VERSION,
            storage: None,
            cleanup: None,
        }
    }
}

pub(crate) fn directory() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".config"))
        })
        .map(|path| path.join("benche"))
}

pub(crate) fn default_storage() -> Result<PathBuf> {
    let path = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".local/share"))
        })
        .map(|path| path.join("benche"))
        .context("set XDG_DATA_HOME or HOME")?;
    let legacy = path.with_file_name("devspace");
    if !path.join("registry.json").exists() && legacy.join("registry.json").exists() {
        return Ok(legacy);
    }
    Ok(path)
}

pub(crate) fn read() -> Result<GlobalConfig> {
    let Some(directory) = directory() else {
        return Ok(GlobalConfig::default());
    };
    let path = directory.join("config.json");
    let path = if path.exists() {
        path
    } else {
        let legacy = directory.with_file_name("devspace").join("config.json");
        if !legacy.exists() {
            return Ok(GlobalConfig::default());
        }
        legacy
    };
    let config: GlobalConfig = read_json(&path)?;
    check_version(config.version)?;
    ensure!(
        config
            .storage
            .as_ref()
            .is_none_or(|path| path.is_absolute()),
        "configured storage path must be absolute"
    );
    Ok(config)
}

pub(crate) fn write(config: &GlobalConfig) -> Result<()> {
    let directory =
        directory().context("set XDG_CONFIG_HOME or HOME to configure global storage")?;
    private_dir(&directory)?;
    write_json(&directory.join("config.json"), config)
}

/// Global commands acquire a shared lock for their lifetime. Relocation holds
/// the exclusive lock while updating the default store and its configuration.
pub(crate) fn lock(exclusive: bool) -> Result<Option<File>> {
    let Some(directory) = directory() else {
        return Ok(None);
    };
    private_dir(&directory)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join("lock"))?;
    if exclusive {
        FileExt::lock_exclusive(&lock)?;
    } else {
        FileExt::lock_shared(&lock)?;
    }
    Ok(Some(lock))
}

/// Resolve an existing or future destination without creating its directories.
pub(crate) fn resolve_destination(path: &Path) -> Result<PathBuf> {
    let mut path = path.to_path_buf();
    if let Ok(relative) = path.strip_prefix("~") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .context("HOME is unavailable for ~")?;
        path = home.join(relative);
    }
    ensure!(
        !path.as_os_str().is_empty(),
        "storage path must be nonempty"
    );
    let absolute = std::path::absolute(path)?;
    let mut ancestor = absolute.as_path();
    let mut missing = Vec::new();
    while !ancestor.exists() {
        ensure!(
            !ancestor.is_symlink(),
            "storage path contains a dangling symlink"
        );
        missing.push(
            ancestor
                .file_name()
                .context("invalid storage path")?
                .to_owned(),
        );
        ancestor = ancestor.parent().context("invalid storage parent")?;
    }
    ensure!(
        fs::symlink_metadata(ancestor)?.is_dir() || ancestor != absolute,
        "storage must be a real directory"
    );
    let mut result = fs::canonicalize(ancestor)?;
    ensure!(result.is_dir(), "storage parent must be a directory");
    for part in missing.into_iter().rev() {
        result.push(part);
    }
    Ok(result)
}
