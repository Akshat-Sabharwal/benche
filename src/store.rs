use crate::tree::{Entry, Identity, Manifest};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub(crate) const VERSION: u32 = 1;
pub(crate) const TEMPLATE_CONFIG: &str = "config.benche.yaml";
pub(crate) const LEGACY_TEMPLATE_CONFIG: &str = "config.devspace.yaml";
pub(crate) const ALTERNATE_TEMPLATE_CONFIG: &str = "benche.yaml";
pub(crate) const OLD_TEMPLATE_CONFIG: &str = "devspace.yaml";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateInfo {
    pub name: String,
    pub id: String,
    pub revision: u64,
    pub logical_size: u64,
    pub exclusions: Vec<String>,
    #[serde(default)]
    pub inclusions: Vec<String>,
    pub package_manager: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub template_config: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaffold: Option<crate::ScaffoldSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceInfo {
    pub name: String,
    pub id: String,
    pub template: String,
    pub state: String,
    pub path: Option<PathBuf>,
    pub logical_size: u64,
    pub stored_size: u64,
    pub incognito: bool,
    pub exclusions: Vec<String>,
    pub inclusions: Vec<String>,
    pub package_manager: Option<String>,
    pub adopted_baseline: bool,
    #[serde(skip)]
    pub has_git: bool,
    pub template_config_excluded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaffold: Option<crate::ScaffoldSpec>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Registry {
    pub version: u32,
    pub templates: Vec<TemplateInfo>,
    #[serde(default)]
    pub template_revisions: BTreeMap<String, u64>,
    pub instances: BTreeMap<String, String>,
    pub sessions: BTreeMap<String, Session>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: VERSION,
            templates: Vec::new(),
            template_revisions: BTreeMap::new(),
            instances: BTreeMap::new(),
            sessions: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct TemplateManifest {
    pub version: u32,
    pub entries: Manifest,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct TemplateMetadata {
    pub version: u32,
    pub info: TemplateInfo,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TemplateConfig {
    pub version: u32,
    pub description: Option<String>,
    #[serde(alias = "package-manager")]
    pub package_manager: Option<String>,
    #[serde(alias = "exclude")]
    pub exclusions: Vec<String>,
    #[serde(alias = "include")]
    pub inclusions: Vec<String>,
}

impl Default for TemplateConfig {
    fn default() -> Self {
        Self {
            version: VERSION,
            description: None,
            package_manager: None,
            exclusions: Vec::new(),
            inclusions: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Instance {
    pub version: u32,
    pub id: String,
    pub template_id: String,
    pub template_name: String,
    pub template_revision: u64,
    pub exclusions: Vec<String>,
    #[serde(default)]
    pub inclusions: Vec<String>,
    #[serde(default)]
    pub template_config: bool,
    pub generation: String,
    pub incognito: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "operation", content = "entry", rename_all = "snake_case")]
pub(crate) enum Change {
    Added(Entry),
    Modified(Entry),
    Deleted,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Generation {
    pub version: u32,
    pub previous: Option<String>,
    pub effective: Manifest,
    pub changes: BTreeMap<String, Change>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Session {
    pub target: PathBuf,
    pub identity: Identity,
    pub phase: Phase,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Phase {
    Opening,
    Open,
    Saving,
    Ready {
        generation: Option<String>,
        expected: Manifest,
    },
    Cleaning {
        expected: Manifest,
    },
}

impl Phase {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Open => "open",
            Self::Saving => "saving",
            Self::Ready { .. } => "snapshot_ready",
            Self::Cleaning { .. } => "cleanup_pending",
        }
    }
}

pub(crate) fn private_dir(path: &Path) -> Result<()> {
    if !path.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
    }
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir() && meta.uid() == unsafe { libc::geteuid() },
        "data directory must be an owned directory: {}",
        path.display()
    );
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .with_context(|| format!("read {}", path.display()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("missing metadata directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut writer = BufWriter::new(&mut temp);
        serde_json::to_writer_pretty(&mut writer, value)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
    temp.as_file().sync_all()?;
    temp.persist(path)
        .with_context(|| format!("publish {}", path.display()))?;
    sync_dir(parent)
}

pub(crate) fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}

pub(crate) fn check_version(version: u32) -> Result<()> {
    ensure!(version == VERSION, "unsupported storage format {version}");
    Ok(())
}

pub(crate) fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
