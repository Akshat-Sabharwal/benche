use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::{CString, OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Component, Path, PathBuf},
};

pub(crate) type Manifest = BTreeMap<String, Entry>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Entry {
    Directory { mode: u32 },
    File { mode: u32, hash: String, size: u64 },
    Symlink { target: Vec<u8> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Identity {
    dev: u64,
    ino: u64,
}

fn mount_id(file: &File) -> Result<u64> {
    // Linux can retrieve the mount ID directly from the open descriptor.
    // Older kernels expose it through fdinfo instead.
    let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
    let result = unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID,
            stat.as_mut_ptr(),
        )
    };
    if result == 0 {
        let stat = unsafe { stat.assume_init() };
        if stat.stx_mask & libc::STATX_MNT_ID != 0 {
            return Ok(stat.stx_mnt_id);
        }
    }
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    let id = info
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:"))
        .context("cannot determine mount identity")?;
    Ok(id.trim().parse()?)
}

fn fd_identity(file: &File) -> Result<Identity> {
    let meta = file.metadata()?;
    Ok(Identity {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

fn root_fd(root: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)
        .with_context(|| format!("open directory {}", root.display()))
}

pub(crate) fn identity(root: &Path) -> Result<Identity> {
    fd_identity(&root_fd(root)?)
}

fn name_c(name: &OsStr) -> Result<CString> {
    Ok(CString::new(name.as_bytes())?)
}

fn open_at(parent: &File, name: &OsStr, flags: i32, mode: u32) -> Result<File> {
    let name = name_c(name)?;
    // Every component is opened explicitly, and the kernel refuses symlink following.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    // openat returned an owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn stat_at(parent: &File, name: &OsStr) -> Result<libc::stat> {
    let name = name_c(name)?;
    let mut stat = std::mem::MaybeUninit::uninit();
    let result = unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result < 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { stat.assume_init() })
}

fn proc_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn same_stat(first: &libc::stat, second: &libc::stat) -> bool {
    first.st_dev == second.st_dev
        && first.st_ino == second.st_ino
        && first.st_mode == second.st_mode
        && first.st_size == second.st_size
        && first.st_mtime == second.st_mtime
        && first.st_mtime_nsec == second.st_mtime_nsec
        && first.st_ctime == second.st_ctime
        && first.st_ctime_nsec == second.st_ctime_nsec
}

fn check_open(file: &File, stat: &libc::stat, mount: u64) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(
        meta.dev() == stat.st_dev && meta.ino() == stat.st_ino,
        "entry changed while opening"
    );
    ensure!(
        mount_id(file)? == mount,
        "nested mount points are unsupported"
    );
    Ok(())
}

pub(crate) fn valid_relative(relative: &str) -> Result<()> {
    ensure!(
        !relative.is_empty()
            && !relative.starts_with('/')
            && relative.split('/').all(|part| !part.is_empty()
                && part != "."
                && part != ".."
                && !part.contains('\0')),
        "invalid relative path: {relative}"
    );
    Ok(())
}

fn parent_at(root: &File, relative: &str, mount: u64) -> Result<(File, OsString)> {
    valid_relative(relative)?;
    let path = Path::new(relative);
    let mut parent = root.try_clone()?;
    for part in path.parent().context("missing parent")?.components() {
        let Component::Normal(name) = part else {
            bail!("invalid path {relative}");
        };
        let next = open_at(&parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
        ensure!(
            mount_id(&next)? == mount,
            "nested mount point at {relative}"
        );
        parent = next;
    }
    Ok((
        parent,
        path.file_name().context("missing filename")?.to_owned(),
    ))
}

fn hash_stream(mut input: impl Read, mut output: impl Write) -> Result<(String, u64)> {
    let mut hash = blake3::Hasher::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        output.write_all(&buffer[..count])?;
        size += count as u64;
    }
    Ok((hash.finalize().to_hex().to_string(), size))
}

#[derive(Clone, Copy)]
enum Scan {
    Contents,
    DurableContents,
    Metadata,
}

fn read_entry(
    parent: &File,
    name: &OsStr,
    relative: &str,
    mount: u64,
    scan: Scan,
) -> Result<Entry> {
    let stat = stat_at(parent, name)?;
    let mode = stat.st_mode & 0o7777;
    let kind = stat.st_mode & libc::S_IFMT;
    if name == ".git" && kind != libc::S_IFDIR {
        bail!("external Git metadata is unsupported: {relative}");
    }
    if relative.ends_with(".git/commondir") || relative.ends_with(".git/objects/info/alternates") {
        bail!("external Git metadata is unsupported: {relative}");
    }
    let entry = match kind {
        libc::S_IFDIR => {
            let dir = open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
            check_open(&dir, &stat, mount)?;
            Entry::Directory { mode }
        }
        libc::S_IFREG if matches!(scan, Scan::Metadata) => Entry::File {
            mode,
            hash: String::new(),
            size: stat.st_size.try_into()?,
        },
        libc::S_IFREG => {
            let file = open_at(parent, name, libc::O_RDONLY | libc::O_NONBLOCK, 0)?;
            check_open(&file, &stat, mount)?;
            ensure!(
                file.metadata()?.is_file(),
                "file type changed at {relative}"
            );
            let (hash, size) = hash_stream(&file, io::sink())?;
            if matches!(scan, Scan::DurableContents) {
                file.sync_all()?;
            }
            Entry::File { mode, hash, size }
        }
        libc::S_IFLNK => {
            let target = fs::read_link(proc_path(parent).join(name))?;
            Entry::Symlink {
                target: target.into_os_string().into_vec(),
            }
        }
        _ => bail!("unsupported file type at {relative}"),
    };
    ensure!(
        same_stat(&stat, &stat_at(parent, name)?),
        "entry changed while scanning: {relative}"
    );
    Ok(entry)
}

fn scan_dir(
    dir: &File,
    prefix: &str,
    mount: u64,
    entries: &mut Manifest,
    scan: Scan,
) -> Result<()> {
    let before = dir.metadata()?;
    for child in fs::read_dir(proc_path(dir))? {
        let name = child?.file_name();
        let text = name.to_str().context("non-UTF-8 workspace path")?;
        let relative = if prefix.is_empty() {
            text.to_owned()
        } else {
            format!("{prefix}/{text}")
        };
        valid_relative(&relative)?;
        let entry = read_entry(dir, &name, &relative, mount, scan)
            .with_context(|| format!("scan {relative}"))?;
        if matches!(entry, Entry::Directory { .. }) {
            let stat = stat_at(dir, &name)?;
            let child_dir = open_at(dir, &name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
            check_open(&child_dir, &stat, mount)?;
            scan_dir(&child_dir, &relative, mount, entries, scan)?;
            ensure!(
                same_stat(&stat, &stat_at(dir, &name)?),
                "directory changed while scanning: {relative}"
            );
        }
        entries.insert(relative, entry);
    }
    let after = dir.metadata()?;
    ensure!(
        before.mtime() == after.mtime()
            && before.mtime_nsec() == after.mtime_nsec()
            && before.ctime() == after.ctime()
            && before.ctime_nsec() == after.ctime_nsec(),
        "directory changed while scanning: {prefix}"
    );
    if matches!(scan, Scan::DurableContents) {
        dir.sync_all()?;
    }
    Ok(())
}

fn scan_fd(root: &File) -> Result<Manifest> {
    let mut entries = Manifest::new();
    scan_dir(root, "", mount_id(root)?, &mut entries, Scan::Contents)?;
    Ok(entries)
}

/// For display only. Regular files have sizes but no content hashes.
pub(crate) fn listing(root: &Path) -> Result<Manifest> {
    let root = root_fd(root)?;
    let mut entries = Manifest::new();
    scan_dir(&root, "", mount_id(&root)?, &mut entries, Scan::Metadata)?;
    Ok(entries)
}

pub(crate) fn scan(root: &Path) -> Result<Manifest> {
    scan_fd(&root_fd(root)?)
}

/// Recovery may find a complete tree whose final flushes were interrupted.
pub(crate) fn scan_durable(root: &Path) -> Result<Manifest> {
    let root = root_fd(root)?;
    let mut entries = Manifest::new();
    scan_dir(
        &root,
        "",
        mount_id(&root)?,
        &mut entries,
        Scan::DurableContents,
    )?;
    Ok(entries)
}

pub(crate) fn copy_blob(
    root: &Path,
    relative: &str,
    entry: &Entry,
    destination: &Path,
) -> Result<()> {
    let Entry::File { hash, size, .. } = entry else {
        bail!("expected a regular file");
    };
    let root = root_fd(root)?;
    let mount = mount_id(&root)?;
    let (parent, name) = parent_at(&root, relative, mount)?;
    let stat = stat_at(&parent, &name)?;
    ensure!(
        stat.st_mode & libc::S_IFMT == libc::S_IFREG,
        "file type changed: {relative}"
    );
    let source = open_at(&parent, &name, libc::O_RDONLY | libc::O_NONBLOCK, 0)?;
    check_open(&source, &stat, mount)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(destination)?;
    let (actual_hash, actual_size) = hash_stream(source, &mut output)?;
    ensure!(
        &actual_hash == hash && actual_size == *size && same_stat(&stat, &stat_at(&parent, &name)?),
        "file changed while copying: {relative}"
    );
    output.sync_all()?;
    Ok(())
}

pub(crate) fn materialize(
    root: &Path,
    manifest: &Manifest,
    mut source: impl FnMut(&str, &Entry) -> Result<PathBuf>,
) -> Result<()> {
    let root = root_fd(root)?;
    let mount = mount_id(&root)?;
    ensure!(
        fs::read_dir(proc_path(&root))?.next().is_none(),
        "target directory is not empty"
    );
    let mut pending_sync = Vec::new();
    for (relative, entry) in manifest {
        valid_relative(relative)?;
        let (parent, name) = parent_at(&root, relative, mount)?;
        match entry {
            Entry::Directory { .. } => {
                let name = name_c(&name)?;
                let result = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
                if result < 0 {
                    return Err(io::Error::last_os_error().into());
                }
            }
            Entry::File { mode, hash, size } => {
                let path = source(relative, entry)?;
                let input = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(path)?;
                ensure!(input.metadata()?.is_file(), "invalid stored blob");
                let mut output = open_at(
                    &parent,
                    &name,
                    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                    0o600,
                )?;
                let (actual_hash, actual_size) = hash_stream(input, &mut output)?;
                ensure!(
                    &actual_hash == hash && actual_size == *size,
                    "stored content is corrupt: {relative}"
                );
                output.set_permissions(fs::Permissions::from_mode(*mode))?;
                pending_sync.push(output);
                if pending_sync.len() == 64 {
                    sync_files(&mut pending_sync)?;
                }
            }
            Entry::Symlink { target } => {
                let name = name_c(&name)?;
                let target = CString::new(target.clone())?;
                let result =
                    unsafe { libc::symlinkat(target.as_ptr(), parent.as_raw_fd(), name.as_ptr()) };
                if result < 0 {
                    return Err(io::Error::last_os_error().into());
                }
            }
        }
    }
    sync_files(&mut pending_sync)?;
    for (relative, entry) in manifest.iter().rev() {
        if let Entry::Directory { mode } = entry {
            let (parent, name) = parent_at(&root, relative, mount)?;
            let dir = open_at(&parent, &name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
            ensure!(mount_id(&dir)? == mount, "nested mount point at {relative}");
            dir.set_permissions(fs::Permissions::from_mode(*mode))?;
            pending_sync.push(dir);
            if pending_sync.len() == 64 {
                sync_files(&mut pending_sync)?;
            }
        }
    }
    sync_files(&mut pending_sync)?;
    root.sync_all()?;
    ensure!(
        &scan_fd(&root)? == manifest,
        "materialized tree did not match saved manifest"
    );
    Ok(())
}

/// Flush independent files concurrently, keeping the number of open descriptors
/// bounded. All flushes must succeed before the tree can be published.
fn sync_files(files: &mut Vec<File>) -> Result<()> {
    if files.len() < 8 {
        for file in files.iter() {
            file.sync_all()?;
        }
    } else {
        std::thread::scope(|scope| -> Result<()> {
            let workers: Vec<_> = files
                .chunks(files.len().div_ceil(8))
                .map(|chunk| {
                    scope.spawn(move || -> io::Result<()> {
                        for file in chunk {
                            file.sync_all()?;
                        }
                        Ok(())
                    })
                })
                .collect();
            for worker in workers {
                worker
                    .join()
                    .map_err(|_| anyhow::anyhow!("file sync worker panicked"))??;
            }
            Ok(())
        })?;
    }
    files.clear();
    Ok(())
}

pub(crate) fn remove_verified(root: &Path, expected: &Manifest, allow_missing: bool) -> Result<()> {
    let dir = root_fd(root)?;
    let initial = fd_identity(&dir)?;
    let mount = mount_id(&dir)?;
    let current = scan_fd(&dir)?;
    if allow_missing {
        ensure!(
            current
                .iter()
                .all(|(path, entry)| expected.get(path) == Some(entry)),
            "workspace contains new or changed entries; preserved for recovery"
        );
    } else {
        ensure!(
            &current == expected,
            "workspace changed after snapshot; preserved for recovery"
        );
    }
    let mut pending_parent: Option<(File, Identity)> = None;
    for (relative, entry) in current.iter().rev() {
        ensure!(identity(root)? == initial, "working directory was replaced");
        let (parent, name) = parent_at(&dir, relative, mount)?;
        ensure!(
            &read_entry(&parent, &name, relative, mount, Scan::Contents)? == entry,
            "workspace entry changed: {relative}"
        );
        let flags = if matches!(entry, Entry::Directory { .. }) {
            libc::AT_REMOVEDIR
        } else {
            0
        };
        let name = name_c(&name)?;
        let metadata = parent.metadata()?;
        let parent_identity = Identity {
            dev: metadata.dev(),
            ino: metadata.ino(),
        };
        // Flush every directory's removals together before advancing to the
        // next parent. Use the open directory's identity in case it was moved.
        if let Some((previous, identity)) = pending_parent.take() {
            if identity != parent_identity {
                previous.sync_all()?;
            }
        }
        let permissions = metadata.permissions();
        let original_mode = permissions.mode();
        let needs_write = original_mode & 0o200 == 0;
        if needs_write {
            parent.set_permissions(fs::Permissions::from_mode(original_mode | 0o200))?;
        }
        let result = unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) };
        let unlink_error = (result < 0).then(io::Error::last_os_error);
        if needs_write {
            parent.set_permissions(permissions)?;
        }
        if let Some(error) = unlink_error {
            return Err(error).with_context(|| format!("remove {relative}"));
        }
        pending_parent = Some((parent, parent_identity));
    }
    if let Some((parent, _)) = pending_parent {
        parent.sync_all()?;
    }
    ensure!(identity(root)? == initial, "working directory was replaced");
    ensure!(
        fs::read_dir(proc_path(&dir))?.next().is_none(),
        "new files appeared during cleanup"
    );
    dir.sync_all()?;
    Ok(())
}
