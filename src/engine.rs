use crate::{
    ScaffoldSpec, SpaceBatch, WorkspaceLog, config,
    inspection::{self, WorkspaceDetails},
    store::*,
    tree::{self, Entry, Manifest},
};
use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy)]
enum CreationSource<'a> {
    Template(Option<&'a str>),
    Scaffold(&'a ScaffoldSpec),
}

enum CreationTarget {
    Closed,
    Open(PathBuf),
    Adopt(PathBuf),
}

/// Local workspace operations. All operations share an advisory state lock.
pub struct Engine {
    root: PathBuf,
    _global_lock: Option<File>,
}

impl Engine {
    fn data_directory(data_dir: Option<PathBuf>) -> Result<PathBuf> {
        if let Some(path) =
            data_dir.or_else(|| std::env::var_os("BENCHE_DATA_DIR").map(PathBuf::from))
        {
            return Ok(path);
        }
        Self::global_storage()
    }

    pub fn global_storage() -> Result<PathBuf> {
        match config::read()?.storage {
            Some(path) => Ok(path),
            None => config::default_storage(),
        }
    }

    /// Move the configured store and persist its new location. The old store is
    /// cleared only after a complete, verified destination is durable.
    pub fn configure_storage(path: &Path) -> Result<PathBuf> {
        let _global_lock = config::lock(true)?
            .context("set XDG_CONFIG_HOME or HOME to configure global storage")?;
        let mut settings = config::read()?;
        if let Some(cleanup) = &settings.cleanup {
            if cleanup.path.exists() {
                ensure!(
                    tree::identity(&cleanup.path)? == cleanup.identity,
                    "previous storage directory was replaced; preserve it for manual review"
                );
                let previous = Self {
                    root: cleanup.path.clone(),
                    _global_lock: None,
                };
                let _lock = previous.lock()?;
                Self::finish_storage_cleanup(cleanup)?;
            }
            settings.cleanup = None;
            config::write(&settings)?;
        }
        let source = config::resolve_destination(&match &settings.storage {
            Some(path) => path.clone(),
            None => config::default_storage()?,
        })?;
        let destination = config::resolve_destination(path)?;
        let config_dir =
            fs::canonicalize(config::directory().context("missing config directory")?)?;
        ensure!(
            destination.parent().is_some()
                && std::env::var_os("HOME")
                    .and_then(|home| fs::canonicalize(home).ok())
                    .is_none_or(|home| destination != home),
            "unsafe storage directory"
        );
        ensure!(
            !config_dir.starts_with(&destination),
            "storage must not contain the global configuration directory"
        );
        if source == destination {
            Self::new(Some(destination.clone()))?;
            settings.storage = Some(destination.clone());
            config::write(&settings)?;
            return Ok(destination);
        }
        ensure!(
            !destination.starts_with(&source) && !source.starts_with(&destination),
            "storage source and destination must be separate directories"
        );
        if !source.join("registry.json").exists() {
            ensure!(
                !source.exists() || fs::read_dir(&source)?.next().is_none(),
                "current storage directory is missing its registry; preserve it for recovery"
            );
            ensure!(
                !destination.exists()
                    || destination.join("registry.json").is_file()
                    || fs::read_dir(&destination)?.next().is_none(),
                "destination must be empty or an existing Benche store"
            );
            Self::new(Some(destination.clone()))?;
            settings.storage = Some(destination.clone());
            config::write(&settings)?;
            return Ok(destination);
        }

        let current = Self::new(Some(source.clone()))?;
        let _source_lock = current.lock()?;
        let registry = current.registry()?;
        for session in registry.sessions.values() {
            ensure!(
                !destination.starts_with(&session.target)
                    && !session.target.starts_with(&destination),
                "destination overlaps an open workspace"
            );
        }
        for entry in fs::read_dir(&source)? {
            let name = entry?.file_name();
            ensure!(
                [
                    "registry.json",
                    "templates",
                    "instances",
                    "recovery",
                    "lock"
                ]
                .iter()
                .any(|expected| name == *expected),
                "storage contains an unexpected entry {}; move it out before relocating",
                name.to_string_lossy()
            );
        }
        ensure!(
            !config_dir.starts_with(&source),
            "current storage contains the global configuration directory"
        );
        let identity = tree::identity(&source)?;
        let manifest = tree::scan(&source)?;
        let parent = destination.parent().context("missing destination parent")?;
        fs::create_dir_all(parent)?;

        // An identical destination can be reused after an interrupted move
        // that published the copy but had not yet updated the configuration.
        let _destination_lock =
            if destination.exists() && fs::read_dir(&destination)?.next().is_some() {
                ensure!(
                    destination.join("registry.json").is_file(),
                    "destination storage directory must be empty"
                );
                let existing = Self {
                    root: destination.clone(),
                    _global_lock: None,
                };
                let lock = existing.lock()?;
                ensure!(
                    tree::scan(&destination)? == manifest,
                    "destination contains a different store; choose an empty directory"
                );
                private_dir(&destination)?;
                Some(lock)
            } else {
                let stage = tempfile::Builder::new()
                    .prefix(".benche-move-")
                    .tempdir_in(parent)?;
                tree::materialize(stage.path(), &manifest, |relative, _| {
                    Ok(source.join(relative))
                })?;
                ensure!(
                    tree::identity(&source)? == identity && tree::scan(&source)? == manifest,
                    "storage changed during migration"
                );
                fs::rename(stage.path(), &destination)?;
                sync_dir(parent)?;
                let copied = Self {
                    root: destination.clone(),
                    _global_lock: None,
                };
                Some(copied.lock()?)
            };
        ensure!(
            tree::identity(&source)? == identity && tree::scan(&source)? == manifest,
            "storage changed during migration"
        );
        settings.storage = Some(destination.clone());
        settings.cleanup = Some(config::Cleanup {
            path: source,
            identity,
            expected: manifest,
        });
        config::write(&settings)?;
        Self::finish_storage_cleanup(
            settings
                .cleanup
                .as_ref()
                .context("missing storage cleanup record")?,
        )?;
        settings.cleanup = None;
        config::write(&settings)?;
        Ok(destination)
    }

    fn finish_storage_cleanup(cleanup: &config::Cleanup) -> Result<()> {
        ensure!(
            tree::identity(&cleanup.path)? == cleanup.identity,
            "previous storage directory was replaced; preserve it for manual review"
        );
        tree::remove_verified(&cleanup.path, &cleanup.expected, true)
            .context("new storage is active; previous storage cleanup is pending")?;
        ensure!(
            tree::identity(&cleanup.path)? == cleanup.identity,
            "previous storage directory was replaced"
        );
        fs::remove_dir(&cleanup.path)?;
        sync_dir(
            cleanup
                .path
                .parent()
                .context("missing previous storage parent")?,
        )
    }

    /// Read names from the committed registry for shell completion, without
    /// creating a store, acquiring the workspace lock or scanning any workspace.
    pub fn completion_names(data_dir: Option<PathBuf>) -> Result<(Vec<String>, Vec<String>)> {
        let engine = Self {
            root: Self::data_directory(data_dir)?,
            _global_lock: None,
        };
        let registry = if engine.registry_path().exists() {
            engine.registry()?
        } else {
            Registry::default()
        };
        let mut templates = BTreeSet::from(["empty".to_owned()]);
        for template in registry
            .templates
            .iter()
            .filter(|info| info.owner.is_none())
        {
            templates.insert(template.name.clone());
            templates.insert(format!("{}@{}", template.name, template.revision));
        }
        Ok((
            registry.instances.into_keys().collect(),
            templates.into_iter().collect(),
        ))
    }

    pub fn new(data_dir: Option<PathBuf>) -> Result<Self> {
        let global_lock = if data_dir.is_none() && std::env::var_os("BENCHE_DATA_DIR").is_none() {
            config::lock(false)?
        } else {
            None
        };
        let root = Self::data_directory(data_dir)?;
        ensure!(
            !root.as_os_str().is_empty(),
            "data directory must be nonempty"
        );
        // Avoid creating private state in a user's home directory or the filesystem root.
        if root.exists() {
            let canonical = fs::canonicalize(&root)?;
            ensure!(
                canonical.parent().is_some()
                    && std::env::var_os("HOME").is_none_or(|home| canonical != home),
                "unsafe data directory"
            );
        }
        private_dir(&root)?;
        let engine = Self {
            root: fs::canonicalize(root)?,
            _global_lock: global_lock,
        };
        let _lock = engine.lock()?;
        for dir in ["templates", "instances", "recovery"] {
            private_dir(&engine.root.join(dir))?;
        }
        if !engine.registry_path().exists() {
            ensure!(
                fs::read_dir(engine.root.join("instances"))?
                    .next()
                    .is_none()
                    && fs::read_dir(engine.root.join("templates"))?
                        .next()
                        .is_none(),
                "registry is missing from an existing data store; preserve the data for recovery"
            );
            engine.save_registry(&Registry::default())?;
        }
        engine.registry()?;
        Ok(engine)
    }

    fn lock(&self) -> Result<File> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.root.join("lock"))?;
        FileExt::lock_exclusive(&lock)?;
        Ok(lock)
    }
    fn registry_path(&self) -> PathBuf {
        self.root.join("registry.json")
    }
    fn registry(&self) -> Result<Registry> {
        let registry: Registry = read_json(&self.registry_path())?;
        check_version(registry.version)?;
        ensure!(
            registry
                .instances
                .values()
                .all(|id| uuid::Uuid::parse_str(id).is_ok())
                && registry
                    .templates
                    .iter()
                    .all(|info| uuid::Uuid::parse_str(&info.id).is_ok()
                        && info
                            .owner
                            .as_ref()
                            .is_none_or(|owner| registry.instances.values().any(|id| id == owner)))
                && registry
                    .sessions
                    .keys()
                    .all(|id| registry.instances.values().any(|value| value == id)),
            "invalid registry identities"
        );
        Ok(registry)
    }
    fn save_registry(&self, registry: &Registry) -> Result<()> {
        write_json(&self.registry_path(), registry)
    }
    fn instance_dir(&self, id: &str) -> PathBuf {
        self.root.join("instances").join(id)
    }
    fn template_dir(&self, id: &str) -> PathBuf {
        self.root.join("templates").join(id)
    }
    fn blobs(&self, id: &str) -> PathBuf {
        self.instance_dir(id).join("delta/blobs")
    }
    fn generation_path(&self, id: &str, generation: &str) -> PathBuf {
        self.instance_dir(id)
            .join("delta")
            .join(generation)
            .join("manifest.json")
    }
    fn instance(&self, id: &str) -> Result<Instance> {
        let instance: Instance = read_json(&self.instance_dir(id).join("metadata.json"))?;
        check_version(instance.version)?;
        ensure!(instance.id == id, "instance identity mismatch");
        ensure!(
            uuid::Uuid::parse_str(&instance.generation).is_ok()
                && (instance.template_id == "empty"
                    || uuid::Uuid::parse_str(&instance.template_id).is_ok()),
            "invalid instance references"
        );
        Ok(instance)
    }
    fn save_instance(&self, instance: &Instance) -> Result<()> {
        write_json(
            &self.instance_dir(&instance.id).join("metadata.json"),
            instance,
        )
    }
    fn generation(&self, instance: &Instance) -> Result<Generation> {
        self.read_generation(&instance.id, &instance.generation)
    }
    fn read_generation(&self, id: &str, generation: &str) -> Result<Generation> {
        ensure!(
            uuid::Uuid::parse_str(generation).is_ok(),
            "invalid generation identity"
        );
        let data: Generation = read_json(&self.generation_path(id, generation))?;
        check_version(data.version)?;
        Ok(data)
    }
    fn save_generation(
        &self,
        instance: &Instance,
        generation: &str,
        data: &Generation,
    ) -> Result<()> {
        let path = self.generation_path(&instance.id, generation);
        private_dir(path.parent().context("missing generation directory")?)?;
        write_json(&path, data)?;
        sync_dir(&self.instance_dir(&instance.id).join("delta"))
    }
    fn template_manifest(&self, id: &str) -> Result<Manifest> {
        if id == "empty" {
            return Ok(Manifest::new());
        }
        let manifest: TemplateManifest = read_json(&self.template_dir(id).join("manifest.json"))?;
        check_version(manifest.version)?;
        Ok(manifest.entries)
    }
    fn empty_template() -> TemplateInfo {
        TemplateInfo {
            name: "empty".into(),
            id: "empty".into(),
            revision: 1,
            logical_size: 0,
            exclusions: vec![],
            inclusions: vec![],
            package_manager: None,
            description: None,
            template_config: false,
            owner: None,
            scaffold: None,
        }
    }
    fn resolve_template(registry: &Registry, name: &str) -> Result<TemplateInfo> {
        if matches!(name, "empty" | "empty@1") {
            return Ok(Self::empty_template());
        }
        let (base, revision) = if let Some((base, version)) = name.rsplit_once('@') {
            (
                base,
                Some(
                    version
                        .parse::<u64>()
                        .context("invalid template revision")?,
                ),
            )
        } else {
            (name, None)
        };
        registry
            .templates
            .iter()
            .filter(|info| {
                info.owner.is_none()
                    && info.name == base
                    && revision.is_none_or(|version| info.revision == version)
            })
            .max_by_key(|info| info.revision)
            .or_else(|| {
                registry
                    .templates
                    .iter()
                    .find(|info| info.owner.is_none() && info.id == name)
            })
            .cloned()
            .with_context(|| format!("unknown template {name}"))
    }

    pub fn template_add(
        &self,
        name: &str,
        directory: &Path,
        exclusions: Vec<String>,
        package_manager: Option<String>,
    ) -> Result<TemplateInfo> {
        Ok(self
            .template_add_many(
                &[(name.to_owned(), directory.to_path_buf())],
                exclusions,
                package_manager,
            )?
            .remove(0))
    }

    pub fn template_add_many(
        &self,
        sources: &[(String, PathBuf)],
        exclusions: Vec<String>,
        package_manager: Option<String>,
    ) -> Result<Vec<TemplateInfo>> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let mut infos = Vec::new();
        for (name, directory) in sources {
            let directory = fs::canonicalize(directory)?;
            let info = self.capture_template(
                &directory,
                Self::new_template_revision(
                    &registry,
                    name,
                    exclusions.clone(),
                    package_manager.clone(),
                )?,
                None,
            )?;
            Self::register_template(&mut registry, &info);
            infos.push(info);
        }
        self.save_registry(&registry)?;
        Ok(infos)
    }

    /// Capture a reusable template from the saved files in the active workspace.
    pub fn template_create(&self, name: &str, target: &Path) -> Result<TemplateInfo> {
        Ok(self
            .template_create_many(&[name.to_owned()], target)?
            .remove(0))
    }

    pub fn template_create_many(
        &self,
        names: &[String],
        target: &Path,
    ) -> Result<Vec<TemplateInfo>> {
        ensure_unique(names)?;
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let directory = fs::canonicalize(target)?;
        let (instance_id, session) = registry
            .sessions
            .iter()
            .find(|(_, session)| session.target == directory)
            .map(|(id, session)| (id.clone(), session.clone()))
            .context("run benche template create from the root of an open workspace")?;
        ensure!(
            matches!(session.phase, Phase::Open),
            "workspace has an interrupted operation; run benche recover first"
        );
        self.check_session(&session)?;
        let instance = self.instance(&instance_id)?;
        let template = registry
            .templates
            .iter()
            .find(|template| template.id == instance.template_id);
        let fallback = TemplateConfig {
            version: VERSION,
            description: template.and_then(|template| template.description.clone()),
            package_manager: template.and_then(|template| template.package_manager.clone()),
            exclusions: instance.exclusions.clone(),
            inclusions: instance.inclusions.clone(),
        };
        let scaffold = template.and_then(|template| template.scaffold.clone());
        let mut infos = Vec::new();
        for name in names {
            let mut revision = Self::new_template_revision(&registry, name, vec![], None)?;
            revision.scaffold = scaffold.clone();
            let info = self.capture_template(&directory, revision, Some(fallback.clone()))?;
            Self::register_template(&mut registry, &info);
            infos.push(info);
        }
        self.check_session(&session)?;
        self.save_registry(&registry)?;
        for info in &infos {
            self.log(
                &instance_id,
                "template_create",
                &format!("{}@{}", info.name, info.revision),
            )?;
        }
        Ok(infos)
    }

    fn new_template_revision(
        registry: &Registry,
        name: &str,
        exclusions: Vec<String>,
        package_manager: Option<String>,
    ) -> Result<TemplateInfo> {
        validate_name(name)?;
        ensure!(
            !matches!(name, "empty" | "builtin")
                && !name.starts_with("builtin:")
                && !name.starts_with("empty:"),
            "reserved template name: {name}"
        );
        for existing in registry.templates.iter().filter(|t| t.owner.is_none()) {
            ensure!(
                !is_descendant(name, &existing.name) && !is_descendant(&existing.name, name),
                "template {name} conflicts with {}. A template cannot also be a group",
                existing.name
            );
        }
        let revision = registry
            .templates
            .iter()
            .filter(|info| info.owner.is_none() && info.name == name)
            .map(|info| info.revision)
            .max()
            .unwrap_or(0)
            .max(registry.template_revisions.get(name).copied().unwrap_or(0))
            + 1;
        Ok(TemplateInfo {
            name: name.into(),
            id: id(),
            revision,
            logical_size: 0,
            exclusions: normalize_paths(exclusions)?,
            inclusions: vec![],
            package_manager,
            description: None,
            template_config: true,
            owner: None,
            scaffold: None,
        })
    }

    fn register_template(registry: &mut Registry, info: &TemplateInfo) {
        registry
            .template_revisions
            .insert(info.name.clone(), info.revision);
        registry.templates.push(info.clone());
    }

    // Capture a complete baseline without modifying the source directory.
    fn capture_template(
        &self,
        directory: &Path,
        mut info: TemplateInfo,
        fallback: Option<TemplateConfig>,
    ) -> Result<TemplateInfo> {
        ensure!(
            !directory.starts_with(&self.root) && !self.root.starts_with(directory),
            "template directory overlaps Benche storage"
        );
        let identity = tree::identity(directory)?;
        let baseline = tree::scan(directory)?;
        if info.template_config {
            let config = read_template_config(directory, &baseline)?
                .or(fallback)
                .unwrap_or_default();
            info.exclusions = normalize_paths(
                config
                    .exclusions
                    .into_iter()
                    .chain(info.exclusions)
                    .collect(),
            )?;
            info.inclusions = normalize_paths(config.inclusions)?;
            info.description = config.description;
            info.package_manager = info.package_manager.take().or(config.package_manager);
        }
        let entries = filtered(
            &baseline,
            &info.exclusions,
            &info.inclusions,
            info.template_config,
        );
        info.logical_size = logical_size(&entries);
        info.package_manager =
            detect_package_manager(directory, &entries, info.package_manager.take())?;
        if let Some(spec) = &mut info.scaffold
            && spec.language == crate::Language::Js
            && let Some(manager) = &info.package_manager
        {
            if spec.managers().contains(&manager.as_str()) {
                spec.package_manager = manager.clone();
            } else {
                // A different runtime's package manager requires a newly
                // configured starter. Preserve the captured files as-is.
                info.scaffold = None;
            }
        }
        let temp = tempfile::Builder::new()
            .prefix(".import-")
            .tempdir_in(self.root.join("templates"))?;
        private_dir(&temp.path().join("tree"))?;
        private_dir(&temp.path().join("blobs"))?;
        for (path, entry) in &entries {
            if let Entry::File { hash, .. } = entry {
                let blob = temp.path().join("blobs").join(hash);
                if !blob.exists() {
                    tree::copy_blob(directory, path, entry, &blob)?;
                }
            }
        }
        tree::materialize(&temp.path().join("tree"), &entries, |_, entry| {
            let Entry::File { hash, .. } = entry else {
                bail!("expected regular file");
            };
            Ok(temp.path().join("blobs").join(hash))
        })?;
        ensure!(
            tree::identity(directory)? == identity && tree::scan(directory)? == baseline,
            "template source changed while importing"
        );
        fs::remove_dir_all(temp.path().join("blobs"))?;
        write_json(
            &temp.path().join("manifest.json"),
            &TemplateManifest {
                version: VERSION,
                entries,
            },
        )?;
        write_json(
            &temp.path().join("metadata.json"),
            &TemplateMetadata {
                version: VERSION,
                info: info.clone(),
            },
        )?;
        if info.template_config {
            let config = TemplateConfig {
                version: VERSION,
                description: info.description.clone(),
                package_manager: info.package_manager.clone(),
                exclusions: info.exclusions.clone(),
                inclusions: info.inclusions.clone(),
            };
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(temp.path().join(TEMPLATE_CONFIG))?;
            serde_yaml_ng::to_writer(&mut file, &config)?;
            file.sync_all()?;
            sync_dir(temp.path())?;
        }
        fs::rename(temp.path(), self.template_dir(&info.id))?;
        sync_dir(&self.root.join("templates"))?;
        Ok(info)
    }

    pub fn templates(&self) -> Result<Vec<TemplateInfo>> {
        let _lock = self.lock()?;
        let mut templates = self.registry()?.templates;
        templates.retain(|info| info.owner.is_none());
        templates.push(Self::empty_template());
        templates.sort_by(|a, b| (&a.name, a.revision).cmp(&(&b.name, b.revision)));
        Ok(templates)
    }
    pub fn template_remove(&self, name: &str) -> Result<()> {
        self.template_remove_many(&[name.to_owned()])
    }

    pub fn template_remove_many(&self, names: &[String]) -> Result<()> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let mut templates = Vec::new();
        let mut ids = BTreeSet::new();
        for name in names {
            let template = Self::resolve_template(&registry, name)?;
            ensure!(template.id != "empty", "empty template cannot be removed");
            ensure!(
                ids.insert(template.id.clone()),
                "duplicate template revision: {name}"
            );
            templates.push(template);
        }
        for id in registry.instances.values() {
            ensure!(
                !ids.contains(&self.instance(id)?.template_id),
                "template revision is in use"
            );
        }
        for template in templates {
            let last_revision = registry
                .template_revisions
                .entry(template.name)
                .or_default();
            *last_revision = (*last_revision).max(template.revision);
        }
        registry.templates.retain(|info| !ids.contains(&info.id));
        self.save_registry(&registry)?;
        for id in ids {
            remove_template_tree(&self.template_dir(&id))?;
        }
        sync_dir(&self.root.join("templates"))
    }

    pub fn create(
        &self,
        name: &str,
        template: Option<&str>,
        exclusions: Vec<String>,
        open: bool,
        incognito: bool,
        target: &Path,
    ) -> Result<InstanceInfo> {
        let targets = if open || incognito {
            vec![target.to_path_buf()]
        } else {
            vec![]
        };
        Ok(self
            .create_from(
                &[name.to_owned()],
                CreationSource::Template(template),
                exclusions,
                incognito,
                &targets,
                true,
            )?
            .remove(0))
    }

    /// Create workspaces with a shared template and file policy.
    pub fn create_many(
        &self,
        names: &[String],
        template: Option<&str>,
        exclusions: Vec<String>,
        incognito: bool,
        targets: &[PathBuf],
    ) -> Result<Vec<InstanceInfo>> {
        self.create_from(
            names,
            CreationSource::Template(template),
            exclusions,
            incognito,
            targets,
            false,
        )
    }

    /// Generate a private baseline for each requested project.
    pub fn create_scaffold_many(
        &self,
        names: &[String],
        spec: &ScaffoldSpec,
        exclusions: Vec<String>,
        incognito: bool,
        targets: &[PathBuf],
    ) -> Result<Vec<InstanceInfo>> {
        spec.validate()?;
        self.create_from(
            names,
            CreationSource::Scaffold(spec),
            exclusions,
            incognito,
            targets,
            false,
        )
    }

    fn create_from(
        &self,
        names: &[String],
        source: CreationSource<'_>,
        exclusions: Vec<String>,
        incognito: bool,
        targets: &[PathBuf],
        allow_adoption: bool,
    ) -> Result<Vec<InstanceInfo>> {
        ensure!(!names.is_empty(), "provide at least one workspace name");
        ensure!(
            (targets.is_empty() && !incognito) || targets.len() == names.len(),
            "provide one target directory per workspace"
        );
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        for name in names {
            validate_name(name)?;
            validate_workspace_name(&registry, name)?;
            registry.instances.insert(name.clone(), String::new());
        }
        for name in names {
            registry.instances.remove(name);
        }
        let exclusions = normalize_paths(exclusions)?;
        if let CreationSource::Template(template) = source {
            Self::resolve_template(&registry, template.unwrap_or("empty"))?;
        }
        let targets = if allow_adoption || incognito {
            self.validate_targets(&registry, targets)?
                .into_iter()
                .map(|target| {
                    if fs::read_dir(&target)?.next().transpose()?.is_some() {
                        ensure!(!incognito, "incognito creation requires an empty directory");
                        ensure!(
                            allow_adoption && matches!(source, CreationSource::Template(None)),
                            "adopting a non-empty directory uses its existing files as the baseline; omit --template"
                        );
                        Ok(CreationTarget::Adopt(target))
                    } else {
                        Ok(CreationTarget::Open(target))
                    }
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            self.available_creation_targets(&registry, targets)?
        };
        let mut targets = targets.into_iter();
        let mut infos = Vec::new();
        for name in names {
            infos.push(self.create_locked(
                &mut registry,
                name,
                source,
                exclusions.clone(),
                incognito,
                targets.next().unwrap_or(CreationTarget::Closed),
            )?);
        }
        self.save_registry(&registry)?;
        Ok(infos)
    }

    fn create_locked(
        &self,
        registry: &mut Registry,
        name: &str,
        source: CreationSource<'_>,
        exclusions: Vec<String>,
        incognito: bool,
        placement: CreationTarget,
    ) -> Result<InstanceInfo> {
        let instance_id = id();
        let mut adopted_session = None;
        let (target, adopt) = match placement {
            CreationTarget::Closed => (None, false),
            CreationTarget::Adopt(path) => (Some(path), true),
            CreationTarget::Open(path) => {
                if fs::read_dir(&path)?.next().transpose()?.is_some() {
                    ensure!(!incognito, "incognito creation requires an empty directory");
                    (None, false)
                } else {
                    (Some(path), false)
                }
            }
        };
        let template = if adopt {
            let directory = target.as_ref().context("missing adoption directory")?;
            ensure!(
                matches!(source, CreationSource::Template(None)),
                "adopting a non-empty directory uses its existing files as the baseline; omit --template"
            );
            ensure!(
                !incognito,
                "cannot adopt a non-empty directory into an incognito instance"
            );
            let session = Session {
                identity: tree::identity(directory)?,
                target: directory.clone(),
                phase: Phase::Open,
            };
            let info = self.capture_template(
                directory,
                TemplateInfo {
                    name: name.into(),
                    id: id(),
                    revision: 1,
                    logical_size: 0,
                    exclusions: normalize_paths(exclusions.clone())?,
                    inclusions: vec![],
                    package_manager: None,
                    description: None,
                    template_config: false,
                    owner: Some(instance_id.clone()),
                    scaffold: None,
                },
                None,
            )?;
            self.check_session(&session)?;
            registry.templates.push(info.clone());
            adopted_session = Some(session);
            info
        } else if let CreationSource::Scaffold(spec) = source {
            let directory = tempfile::tempdir()?;
            spec.generate(directory.path(), name)?;
            let info = self.capture_template(
                directory.path(),
                TemplateInfo {
                    name: format!("builtin:{}", spec.language.name()),
                    id: id(),
                    revision: 1,
                    logical_size: 0,
                    exclusions: normalize_paths(
                        spec.exclusions()
                            .into_iter()
                            .chain(exclusions.clone())
                            .collect(),
                    )?,
                    inclusions: vec![],
                    package_manager: spec.manager(),
                    description: Some(format!("{} · {}", spec.language.label(), spec.framework)),
                    template_config: true,
                    owner: Some(instance_id.clone()),
                    scaffold: Some(spec.clone()),
                },
                None,
            )?;
            registry.templates.push(info.clone());
            info
        } else {
            let CreationSource::Template(template) = source else {
                unreachable!()
            };
            Self::resolve_template(registry, template.unwrap_or("empty"))?
        };
        let exclusions = normalize_paths(
            template
                .exclusions
                .iter()
                .cloned()
                .chain(exclusions)
                .collect(),
        )?;
        let instance = Instance {
            version: VERSION,
            id: instance_id,
            template_id: template.id.clone(),
            template_name: template.name,
            template_revision: template.revision,
            exclusions,
            inclusions: template.inclusions,
            template_config: template.template_config,
            generation: id(),
            incognito,
        };
        private_dir(&self.blobs(&instance.id))?;
        let effective = filtered(
            &self.template_manifest(&instance.template_id)?,
            &instance.exclusions,
            &instance.inclusions,
            instance.template_config,
        );
        self.save_generation(
            &instance,
            &instance.generation,
            &Generation {
                version: VERSION,
                previous: None,
                effective,
                changes: BTreeMap::new(),
            },
        )?;
        self.save_instance(&instance)?;
        sync_dir(&self.root.join("instances"))?;
        registry.instances.insert(name.into(), instance.id.clone());
        if let Some(session) = &adopted_session {
            // The baseline and instance records are durable before we register the
            // existing directory as open. There is no materialization or deletion.
            self.check_session(session)?;
            registry
                .sessions
                .insert(instance.id.clone(), session.clone());
        }
        if target.is_some() {
            self.save_registry(registry)?;
        }
        self.log(&instance.id, "create", name)?;
        if let Some(session) = adopted_session {
            self.log(&instance.id, "adopt", &session.target.display().to_string())?;
        } else if let Some(target) = target {
            return self.open_locked(registry, name, &instance, target);
        }
        self.info(registry, name, &instance)
    }

    fn resolve_instance(&self, registry: &Registry, name: &str) -> Result<Instance> {
        self.instance(
            registry
                .instances
                .get(name)
                .with_context(|| format!("unknown instance {name}"))?,
        )
    }
    fn validate_target(&self, registry: &Registry, target: &Path) -> Result<PathBuf> {
        ensure!(
            fs::symlink_metadata(target)?.is_dir(),
            "target must be a real directory"
        );
        let target = fs::canonicalize(target)?;
        ensure!(
            target.parent().is_some() && std::env::var_os("HOME").is_none_or(|home| target != home),
            "unsafe workspace target"
        );
        ensure!(
            !target.starts_with(&self.root) && !self.root.starts_with(&target),
            "target overlaps Benche storage"
        );
        ensure!(
            !Self::target_in_use(registry, &target)?,
            "target is already assigned to another workspace"
        );
        Ok(target)
    }

    fn target_in_use(registry: &Registry, target: &Path) -> Result<bool> {
        let identity = tree::identity(target)?;
        Ok(registry.sessions.values().any(|session| {
            session.identity == identity
                || target.starts_with(&session.target)
                || session.target.starts_with(target)
        }))
    }

    /// Resolve placement under the registry lock. Populated or already
    /// assigned directories are left untouched and yield closed workspaces.
    fn available_creation_targets(
        &self,
        registry: &Registry,
        targets: &[PathBuf],
    ) -> Result<Vec<CreationTarget>> {
        let mut candidates = Vec::new();
        for target in targets {
            ensure!(
                fs::symlink_metadata(target)?.is_dir(),
                "target must be a real directory"
            );
            let target = fs::canonicalize(target)?;
            let available = fs::read_dir(&target)?.next().transpose()?.is_none()
                && !Self::target_in_use(registry, &target)?;
            candidates.push(available.then_some(target));
        }
        let open_paths: Vec<_> = candidates.iter().flatten().cloned().collect();
        let mut validated = self.validate_targets(registry, &open_paths)?.into_iter();
        Ok(candidates
            .into_iter()
            .map(|candidate| {
                if candidate.is_some() {
                    CreationTarget::Open(validated.next().expect("validated target"))
                } else {
                    CreationTarget::Closed
                }
            })
            .collect())
    }

    fn validate_targets(&self, registry: &Registry, targets: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let mut validated: Vec<PathBuf> = Vec::new();
        for target in targets {
            let target = self.validate_target(registry, target)?;
            let identity = tree::identity(&target)?;
            for previous in &validated {
                ensure!(
                    !target.starts_with(previous)
                        && !previous.starts_with(&target)
                        && tree::identity(previous)? != identity,
                    "workspace target directories overlap"
                );
            }
            validated.push(target);
        }
        Ok(validated)
    }

    fn source(
        &self,
        instance: &Instance,
        baseline: &Manifest,
        path: &str,
        entry: &Entry,
    ) -> Result<PathBuf> {
        let Entry::File { hash, .. } = entry else {
            bail!("expected a regular file");
        };
        if same_content(baseline.get(path), entry) {
            Ok(self
                .template_dir(&instance.template_id)
                .join("tree")
                .join(path))
        } else {
            Ok(self.blobs(&instance.id).join(hash))
        }
    }
    fn materialize(
        &self,
        instance: &Instance,
        session: &Session,
        manifest: &Manifest,
        baseline: &Manifest,
    ) -> Result<()> {
        self.check_session(session)?;
        tree::materialize(&session.target, manifest, |path, entry| {
            self.source(instance, baseline, path, entry)
        })?;
        self.check_session(session)
    }
    fn open_locked(
        &self,
        registry: &mut Registry,
        name: &str,
        instance: &Instance,
        target: PathBuf,
    ) -> Result<InstanceInfo> {
        ensure!(
            !registry.sessions.contains_key(&instance.id),
            "instance already has an active session"
        );
        ensure!(
            fs::read_dir(&target)?.next().is_none(),
            "target directory is not empty"
        );
        let session = Session {
            identity: tree::identity(&target)?,
            target,
            phase: Phase::Opening,
        };
        registry
            .sessions
            .insert(instance.id.clone(), session.clone());
        self.save_registry(registry)?;
        let manifest = self.generation(instance)?.effective;
        let baseline = self.template_manifest(&instance.template_id)?;
        self.materialize(instance, &session, &manifest, &baseline)?;
        registry
            .sessions
            .get_mut(&instance.id)
            .context("missing session")?
            .phase = Phase::Open;
        self.save_registry(registry)?;
        self.log(&instance.id, "open", &session.target.display().to_string())?;
        // Materialization already verified the exact contents of the restored tree.
        Ok(self.describe(
            registry,
            name,
            instance,
            &manifest,
            &baseline,
            logical_size(&manifest),
        ))
    }
    pub fn open(&self, name: &str, target: &Path) -> Result<InstanceInfo> {
        Ok(self
            .open_many(&[name.to_owned()], &[target.to_path_buf()])?
            .remove(0))
    }

    pub fn open_many(&self, names: &[String], targets: &[PathBuf]) -> Result<Vec<InstanceInfo>> {
        ensure!(
            !names.is_empty() && names.len() == targets.len(),
            "provide one target directory per workspace"
        );
        ensure_unique(names)?;
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let targets = self.validate_targets(&registry, targets)?;
        let mut instances = Vec::new();
        for (name, target) in names.iter().zip(&targets) {
            let instance = self.resolve_instance(&registry, name)?;
            ensure!(
                !registry.sessions.contains_key(&instance.id),
                "instance {name} already has an active session"
            );
            ensure!(
                fs::read_dir(target)?.next().is_none(),
                "target directory is not empty: {}",
                target.display()
            );
            instances.push(instance);
        }
        let mut infos = Vec::new();
        for ((name, instance), target) in names.iter().zip(&instances).zip(targets) {
            infos.push(self.open_locked(&mut registry, name, instance, target)?);
        }
        Ok(infos)
    }
    fn check_session(&self, session: &Session) -> Result<()> {
        ensure!(
            tree::identity(&session.target)? == session.identity,
            "registered workspace directory was replaced"
        );
        Ok(())
    }

    pub fn close(&self, target: &Path) -> Result<InstanceInfo> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let target = fs::canonicalize(target)?;
        let id = registry
            .sessions
            .iter()
            .find(|(_, session)| session.target == target)
            .map(|(id, _)| id.clone())
            .with_context(|| {
                if registry
                    .sessions
                    .values()
                    .any(|session| target.starts_with(&session.target))
                {
                    "return to the registered workspace root before closing"
                } else {
                    "current directory is not a registered workspace"
                }
            })?;
        let name = registry
            .instances
            .iter()
            .find(|(_, value)| **value == id)
            .map(|(name, _)| name.clone())
            .context("missing instance name")?;
        let instance = self.instance(&id)?;
        self.close_locked(&mut registry, &name, &instance)
    }

    /// Keep a registered open directory assigned to its workspace while an
    /// environment setup operation writes reconstructable project files.
    pub fn with_open_workspace<T>(
        &self,
        name: &str,
        operation: impl FnOnce(&Path) -> Result<T>,
    ) -> Result<T> {
        let _lock = self.lock()?;
        let registry = self.registry()?;
        let instance = self.resolve_instance(&registry, name)?;
        let session = registry
            .sessions
            .get(&instance.id)
            .context("workspace is not open")?;
        ensure!(
            matches!(session.phase, Phase::Open),
            "workspace has a pending operation"
        );
        self.check_session(session)?;
        let result = operation(&session.target)?;
        self.check_session(session)?;
        Ok(result)
    }

    pub fn switch(&self, name: &str, target: &Path) -> Result<InstanceInfo> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let target = fs::canonicalize(target)?;
        let destination = self.resolve_instance(&registry, name)?;
        ensure!(
            !registry.sessions.contains_key(&destination.id),
            "instance {name} already has an active session"
        );
        let id = registry
            .sessions
            .iter()
            .find(|(_, session)| session.target == target)
            .map(|(id, _)| id.clone())
            .context("current directory is not a registered workspace root")?;
        let current_name = registry
            .instances
            .iter()
            .find(|(_, value)| **value == id)
            .map(|(name, _)| name.clone())
            .context("missing instance name")?;
        let current = self.instance(&id)?;
        self.closable_session(&registry, &current)?;
        self.close_locked(&mut registry, &current_name, &current)?;
        self.open_locked(&mut registry, name, &destination, target)
    }

    pub fn close_many(&self, names: &[String]) -> Result<Vec<InstanceInfo>> {
        ensure_unique(names)?;
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let mut instances = Vec::new();
        for name in names {
            let instance = self.resolve_instance(&registry, name)?;
            self.closable_session(&registry, &instance)?;
            instances.push(instance);
        }
        names
            .iter()
            .zip(&instances)
            .map(|(name, instance)| self.close_locked(&mut registry, name, instance))
            .collect()
    }

    fn closable_session(&self, registry: &Registry, instance: &Instance) -> Result<Session> {
        let session = registry
            .sessions
            .get(&instance.id)
            .context("workspace is not open")?
            .clone();
        self.check_session(&session)?;
        ensure!(
            matches!(session.phase, Phase::Open | Phase::Saving),
            "operation pending; run benche recover"
        );
        Ok(session)
    }

    fn close_locked(
        &self,
        registry: &mut Registry,
        name: &str,
        instance: &Instance,
    ) -> Result<InstanceInfo> {
        let session = self.closable_session(registry, instance)?;
        let id = &instance.id;
        registry
            .sessions
            .get_mut(id)
            .context("missing session")?
            .phase = Phase::Saving;
        self.save_registry(registry)?;
        let actual = tree::scan(&session.target)?;
        let generation = if instance.incognito {
            None
        } else {
            Some(self.snapshot(instance, &session, &actual)?)
        };
        self.check_session(&session)?;
        ensure!(
            tree::scan(&session.target)? == actual,
            "workspace changed during snapshot"
        );
        registry
            .sessions
            .get_mut(id)
            .context("missing session")?
            .phase = Phase::Ready {
            generation,
            expected: actual,
        };
        self.save_registry(registry)?;
        self.finish_close(registry, name, instance, false)
    }

    fn snapshot(
        &self,
        instance: &Instance,
        session: &Session,
        actual: &Manifest,
    ) -> Result<String> {
        let previous = self.generation(instance)?;
        let effective = filtered(
            actual,
            &instance.exclusions,
            &instance.inclusions,
            instance.template_config,
        );
        let baseline = self.template_manifest(&instance.template_id)?;
        let blobs = self.blobs(&instance.id);
        let staging = tempfile::Builder::new()
            .prefix(".stage-")
            .tempdir_in(&blobs)?;
        for (path, entry) in &effective {
            if let Entry::File { hash, size, .. } = entry {
                if same_content(baseline.get(path), entry) {
                    verify_content(
                        &self
                            .template_dir(&instance.template_id)
                            .join("tree")
                            .join(path),
                        hash,
                        *size,
                    )?;
                    continue;
                }
                let destination = blobs.join(hash);
                if !destination.exists() {
                    let staged = staging.path().join(hash);
                    tree::copy_blob(&session.target, path, entry, &staged)?;
                    fs::rename(&staged, &destination)?;
                }
                verify_content(&destination, hash, *size)?;
            }
        }
        sync_dir(&blobs)?;
        let generation = id();
        let changes = changes_from(&previous.effective, &effective);
        // Publish the journal with its generation. A failed save or recovery
        // cannot append a partial or duplicate batch to the active log.
        let mut history = self.saved_spacelog(instance)?;
        if !actual.contains_key(".git") {
            let mut batch = SpaceBatch::from_changes(&previous.effective, &changes);
            if !batch.files.is_empty() {
                batch.saved_at = Some(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs());
                history.push(batch);
            }
        }
        self.save_generation(
            instance,
            &generation,
            &Generation {
                version: VERSION,
                previous: Some(instance.generation.clone()),
                effective,
                changes,
            },
        )?;
        if !history.is_empty() {
            write_json(
                &self
                    .generation_path(&instance.id, &generation)
                    .with_file_name("spacelog.json"),
                &history,
            )?;
        }
        Ok(generation)
    }

    fn saved_spacelog(&self, instance: &Instance) -> Result<Vec<SpaceBatch>> {
        let path = self
            .generation_path(&instance.id, &instance.generation)
            .with_file_name("spacelog.json");
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        read_json(&path)
    }

    fn finish_close(
        &self,
        registry: &mut Registry,
        name: &str,
        instance: &Instance,
        recovering: bool,
    ) -> Result<InstanceInfo> {
        let mut instance = instance.clone();
        let mut session = registry
            .sessions
            .get(&instance.id)
            .context("missing session")?
            .clone();
        self.check_session(&session)?;
        if let Phase::Ready {
            generation,
            expected,
        } = session.phase.clone()
        {
            ensure!(
                tree::scan(&session.target)? == expected,
                "workspace changed before snapshot publication; preserved for recovery"
            );
            if let Some(generation) = generation {
                instance.generation = generation;
                self.validate_snapshot(&instance, &expected)?;
                self.save_instance(&instance)?;
            }
            session.phase = Phase::Cleaning { expected };
            registry
                .sessions
                .insert(instance.id.clone(), session.clone());
            self.save_registry(registry)?;
        }
        let Phase::Cleaning { expected } = &session.phase else {
            bail!("no pending cleanup");
        };
        if !instance.incognito {
            self.validate_snapshot(&instance, expected)?;
        }
        tree::remove_verified(&session.target, expected, recovering)?;
        self.check_session(&session)?;
        // The registry is authoritative: an unregistered instance directory is never opened.
        registry.sessions.remove(&instance.id);
        let mut info = self.info(registry, name, &instance)?;
        let private_baseline = registry
            .templates
            .iter()
            .find(|template| template.owner.as_deref() == Some(&instance.id))
            .map(|template| template.id.clone());
        if instance.incognito {
            registry.instances.remove(name);
            registry
                .templates
                .retain(|template| template.owner.as_deref() != Some(&instance.id));
        }
        self.save_registry(registry)?;
        if instance.incognito {
            fs::remove_dir_all(self.instance_dir(&instance.id))?;
            sync_dir(&self.root.join("instances"))?;
            if let Some(id) = private_baseline {
                remove_template_tree(&self.template_dir(&id))?;
                sync_dir(&self.root.join("templates"))?;
            }
            info.state = "disposed".into();
            info.logical_size = 0;
            info.stored_size = 0;
        } else {
            self.log(&instance.id, "close", &session.target.display().to_string())?;
            self.cleanup_generations(&instance)?;
        }
        Ok(info)
    }

    fn validate_snapshot(&self, instance: &Instance, expected: &Manifest) -> Result<()> {
        let committed = self.generation(instance)?;
        ensure!(
            committed.effective
                == filtered(
                    expected,
                    &instance.exclusions,
                    &instance.inclusions,
                    instance.template_config
                ),
            "snapshot does not match the session; working files preserved"
        );
        let baseline = self.template_manifest(&instance.template_id)?;
        for (path, entry) in &committed.effective {
            if let Entry::File { hash, size, .. } = entry {
                verify_content(&self.source(instance, &baseline, path, entry)?, hash, *size)?;
            }
        }
        Ok(())
    }
    fn cleanup_generations(&self, instance: &Instance) -> Result<()> {
        let manifest = self.generation(instance)?.effective;
        let baseline = self.template_manifest(&instance.template_id)?;
        let referenced = stored_hashes(&manifest, &baseline);
        for entry in fs::read_dir(self.instance_dir(&instance.id).join("delta"))? {
            let entry = entry?;
            if entry.file_name() != "blobs" && entry.file_name() != instance.generation.as_str() {
                fs::remove_dir_all(entry.path())?;
            }
        }
        for entry in fs::read_dir(self.blobs(&instance.id))? {
            let entry = entry?;
            let name = entry.file_name();
            if !referenced.contains_key(name.to_str().unwrap_or("")) {
                if entry.file_type()?.is_dir() {
                    fs::remove_dir_all(entry.path())?;
                } else {
                    fs::remove_file(entry.path())?;
                }
            }
        }
        sync_dir(&self.blobs(&instance.id))?;
        sync_dir(&self.instance_dir(&instance.id).join("delta"))
    }

    pub fn recover(&self) -> Result<Vec<String>> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let sessions = registry.sessions.clone();
        let mut messages = Vec::new();
        let mut incomplete = false;
        for (id, session) in sessions {
            let name = registry
                .instances
                .iter()
                .find(|(_, value)| **value == id)
                .map(|(name, _)| name.clone())
                .context("missing instance name")?;
            let instance = self.instance(&id)?;
            let result = (|| -> Result<&'static str> {
                self.check_session(&session)?;
                let action = match &session.phase {
                    Phase::Open => return Ok("already open"),
                    Phase::Opening => {
                        let actual = tree::scan_durable(&session.target)?;
                        let manifest = self.generation(&instance)?.effective;
                        if actual != manifest {
                            ensure!(
                                actual.is_empty(),
                                "partial materialization preserved; move its files to a safe location and run recover again"
                            );
                            let baseline = self.template_manifest(&instance.template_id)?;
                            self.materialize(&instance, &session, &manifest, &baseline)?;
                        }
                        registry
                            .sessions
                            .get_mut(&id)
                            .context("missing session")?
                            .phase = Phase::Open;
                        self.save_registry(&registry)?;
                        "workspace restored and ready to use"
                    }
                    Phase::Saving => {
                        registry
                            .sessions
                            .get_mut(&id)
                            .context("missing session")?
                            .phase = Phase::Open;
                        self.save_registry(&registry)?;
                        self.cleanup_generations(&instance)?;
                        "working files preserved; run benche close again to save them"
                    }
                    Phase::Ready { expected, .. } => {
                        if tree::scan(&session.target)? != *expected {
                            // No cleanup has begun; a fresh close can preserve the newer workspace state.
                            registry
                                .sessions
                                .get_mut(&id)
                                .context("missing session")?
                                .phase = Phase::Open;
                            self.save_registry(&registry)?;
                            self.cleanup_generations(&instance)?;
                            "newer working files preserved; run benche close again to save them"
                        } else {
                            self.finish_close(&mut registry, &name, &instance, true)?;
                            if instance.incognito {
                                "temporary workspace discarded"
                            } else {
                                "snapshot published and workspace closed"
                            }
                        }
                    }
                    Phase::Cleaning { .. } => {
                        self.finish_close(&mut registry, &name, &instance, true)?;
                        if instance.incognito {
                            "temporary workspace discarded"
                        } else {
                            "verified cleanup completed; workspace closed"
                        }
                    }
                };
                Ok(action)
            })();
            if !matches!(session.phase, Phase::Open) {
                match result {
                    Ok(action) => messages.push(format!("{name}: {action}")),
                    Err(error) => {
                        incomplete = true;
                        messages.push(format!("{name}: recovery still required: {error:#}"))
                    }
                }
            }
        }
        // Closed instances may have abandoned generations after an interruption.
        for id in registry.instances.values() {
            if !registry.sessions.contains_key(id) {
                self.cleanup_generations(&self.instance(id)?)?;
            }
        }
        self.cleanup_orphans(&registry)?;
        ensure!(!incomplete, "{}", messages.join("\n"));
        if messages.is_empty() {
            messages.push("No pending operations".into());
        }
        Ok(messages)
    }

    fn cleanup_orphans(&self, registry: &Registry) -> Result<()> {
        for entry in fs::read_dir(self.root.join("instances"))? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_str().is_some_and(|name| {
                uuid::Uuid::parse_str(name).is_ok()
                    && !registry.instances.values().any(|id| id == name)
            }) {
                fs::remove_dir_all(entry.path())?;
            }
        }
        for entry in fs::read_dir(self.root.join("templates"))? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_str().is_some_and(|name| {
                name.starts_with(".import-")
                    || (uuid::Uuid::parse_str(name).is_ok()
                        && !registry.templates.iter().any(|info| info.id == name))
            }) {
                remove_template_tree(&entry.path())?;
            }
        }
        sync_dir(&self.root.join("instances"))?;
        sync_dir(&self.root.join("templates"))
    }

    fn info(&self, registry: &Registry, name: &str, instance: &Instance) -> Result<InstanceInfo> {
        let generation = self.generation(instance)?;
        let baseline = self.template_manifest(&instance.template_id)?;
        let effective = self.effective_manifest(registry, instance, &generation.effective)?;
        Ok(self.describe(
            registry,
            name,
            instance,
            &generation.effective,
            &baseline,
            logical_size(&effective),
        ))
    }

    fn effective_manifest<'a>(
        &self,
        registry: &Registry,
        instance: &Instance,
        saved: &'a Manifest,
    ) -> Result<Cow<'a, Manifest>> {
        if let Some(live) = self.live_manifest(registry, instance)? {
            Ok(Cow::Owned(filtered(
                &live,
                &instance.exclusions,
                &instance.inclusions,
                instance.template_config,
            )))
        } else {
            Ok(Cow::Borrowed(saved))
        }
    }

    fn live_manifest(&self, registry: &Registry, instance: &Instance) -> Result<Option<Manifest>> {
        if let Some(session) = registry
            .sessions
            .get(&instance.id)
            .filter(|session| matches!(session.phase, Phase::Open))
        {
            self.check_session(session)?;
            Ok(Some(tree::scan(&session.target)?))
        } else {
            Ok(None)
        }
    }

    fn describe(
        &self,
        registry: &Registry,
        name: &str,
        instance: &Instance,
        saved: &Manifest,
        baseline: &Manifest,
        logical: u64,
    ) -> InstanceInfo {
        let session = registry.sessions.get(&instance.id);
        let template = registry
            .templates
            .iter()
            .find(|template| template.id == instance.template_id);
        InstanceInfo {
            name: name.into(),
            id: instance.id.clone(),
            template: format!("{}@{}", instance.template_name, instance.template_revision),
            state: session
                .map_or("closed", |session| session.phase.name())
                .into(),
            path: session.map(|session| session.target.clone()),
            logical_size: logical,
            stored_size: stored_hashes(saved, baseline).values().sum(),
            incognito: instance.incognito,
            exclusions: instance.exclusions.clone(),
            inclusions: instance.inclusions.clone(),
            package_manager: template.and_then(|template| template.package_manager.clone()),
            adopted_baseline: template
                .is_some_and(|template| template.owner.is_some() && template.scaffold.is_none()),
            scaffold: template.and_then(|template| template.scaffold.clone()),
            has_git: match session {
                Some(session) if matches!(session.phase, Phase::Open) => {
                    session.target.join(".git").is_dir()
                }
                _ => saved.contains_key(".git"),
            },
            template_config_excluded: instance.template_config,
        }
    }
    pub fn list(&self) -> Result<Vec<InstanceInfo>> {
        self.list_under(None, true)
    }
    pub fn inspect(&self, name: &str) -> Result<InstanceInfo> {
        let _lock = self.lock()?;
        let registry = self.registry()?;
        self.info(&registry, name, &self.resolve_instance(&registry, name)?)
    }

    /// Look up environment requirements without loading or scanning workspace files.
    pub fn scaffold(&self, name: &str) -> Result<Option<ScaffoldSpec>> {
        let _lock = self.lock()?;
        let registry = self.registry()?;
        let instance = self.resolve_instance(&registry, name)?;
        Ok(registry
            .templates
            .iter()
            .find(|template| template.id == instance.template_id)
            .and_then(|template| template.scaffold.clone()))
    }

    /// Summarize committed storage and session state without scanning every open tree.
    pub fn list_overview(&self) -> Result<Vec<InstanceInfo>> {
        self.list_under(None, false)
    }

    /// List descendants of a semantic namespace, or all instances without a scope.
    pub fn list_under(&self, scope: Option<&str>, live_sizes: bool) -> Result<Vec<InstanceInfo>> {
        self.list_under_many(
            &scope.map(str::to_owned).into_iter().collect::<Vec<_>>(),
            live_sizes,
        )
    }

    pub fn list_under_many(
        &self,
        scopes: &[String],
        live_sizes: bool,
    ) -> Result<Vec<InstanceInfo>> {
        ensure_unique(scopes)?;
        for scope in scopes {
            validate_name(scope)?;
        }
        let _lock = self.lock()?;
        let registry = self.registry()?;
        registry
            .instances
            .iter()
            .filter(|(name, _)| {
                scopes.is_empty() || scopes.iter().any(|scope| is_descendant(name, scope))
            })
            .map(|(name, id)| {
                let instance = self.instance(id)?;
                if live_sizes {
                    return self.info(&registry, name, &instance);
                }
                let generation = self.generation(&instance)?;
                let baseline = self.template_manifest(&instance.template_id)?;
                Ok(self.describe(
                    &registry,
                    name,
                    &instance,
                    &generation.effective,
                    &baseline,
                    logical_size(&generation.effective),
                ))
            })
            .collect()
    }

    /// List only paths present now, with their inclusion policy. Closed
    /// workspaces contain only the files that survived the last save.
    pub fn snapshot_files(&self, name: &str) -> Result<Vec<crate::FileInfo>> {
        let _lock = self.lock()?;
        let registry = self.registry()?;
        let instance = self.resolve_instance(&registry, name)?;
        let files = match registry.sessions.get(&instance.id) {
            Some(session) if matches!(session.phase, Phase::Open) => {
                self.check_session(session)?;
                tree::listing(&session.target)?
            }
            _ => self.generation(&instance)?.effective,
        };
        let included = filtered(
            &files,
            &instance.exclusions,
            &instance.inclusions,
            instance.template_config,
        );
        Ok(files
            .iter()
            .map(|(path, entry)| {
                let state = if included.contains_key(path) {
                    "included"
                } else {
                    "excluded"
                };
                inspection::file_info(path, entry, state)
            })
            .collect())
    }

    /// Git takes precedence, including an initialized repository with no commits.
    pub fn workspace_log(&self, name: &str) -> Result<WorkspaceLog> {
        let lock = self.lock()?;
        let registry = self.registry()?;
        let instance = self.resolve_instance(&registry, name)?;
        if let Some(commits) = self.git_log_locked(&registry, &instance)? {
            return Ok(WorkspaceLog::Git(commits));
        }
        let mut history = self.saved_spacelog(&instance)?;
        if let Some(actual) = self.live_manifest(&registry, &instance)? {
            let previous = self.generation(&instance)?;
            let effective = filtered(
                &actual,
                &instance.exclusions,
                &instance.inclusions,
                instance.template_config,
            );
            let changes = changes_from(&previous.effective, &effective);
            let pending = SpaceBatch::from_changes(&previous.effective, &changes);
            if !pending.files.is_empty() {
                history.push(pending);
            }
        }
        drop(lock);
        history.reverse();
        Ok(WorkspaceLog::Spacelog(history))
    }

    /// Read HEAD without opening a session. Only Git metadata is restored
    /// for a closed workspace, inside a private temporary directory.
    pub fn git_log(&self, name: &str) -> Result<Option<Vec<crate::GitCommit>>> {
        let _lock = self.lock()?;
        let registry = self.registry()?;
        let instance = self.resolve_instance(&registry, name)?;
        self.git_log_locked(&registry, &instance)
    }

    fn git_log_locked(
        &self,
        registry: &Registry,
        instance: &Instance,
    ) -> Result<Option<Vec<crate::GitCommit>>> {
        if let Some(session) = registry.sessions.get(&instance.id)
            && matches!(session.phase, Phase::Open)
        {
            self.check_session(session)?;
            if !session.target.join(".git").try_exists()? {
                return Ok(None);
            }
            return crate::git::read(&session.target).map(Some);
        }
        let mut git = self.generation(instance)?.effective;
        if !git.contains_key(".git") {
            return Ok(None);
        }
        git.retain(|path, _| Path::new(path).starts_with(".git"));
        let baseline = self.template_manifest(&instance.template_id)?;
        let temp = tempfile::tempdir()?;
        tree::materialize(temp.path(), &git, |path, entry| {
            self.source(instance, &baseline, path, entry)
        })?;
        crate::git::read(temp.path()).map(Some)
    }

    /// Inspect the effective file tree and recent history.
    pub fn inspect_details(&self, name: &str) -> Result<WorkspaceDetails> {
        Ok(self.inspect_many(&[name.to_owned()])?.remove(0))
    }

    pub fn inspect_many(&self, names: &[String]) -> Result<Vec<WorkspaceDetails>> {
        ensure_unique(names)?;
        let _lock = self.lock()?;
        let registry = self.registry()?;
        names
            .iter()
            .map(|name| self.inspect_details_locked(&registry, name))
            .collect()
    }

    fn inspect_details_locked(&self, registry: &Registry, name: &str) -> Result<WorkspaceDetails> {
        let instance = self.resolve_instance(registry, name)?;
        let generation = self.generation(&instance)?;
        let baseline = self.template_manifest(&instance.template_id)?;
        let live = self.live_manifest(registry, &instance)?;
        let effective = match &live {
            Some(manifest) => Cow::Owned(filtered(
                manifest,
                &instance.exclusions,
                &instance.inclusions,
                instance.template_config,
            )),
            None => Cow::Borrowed(&generation.effective),
        };
        let info = self.describe(
            registry,
            name,
            &instance,
            &generation.effective,
            &baseline,
            logical_size(&effective),
        );
        let applicable_baseline = filtered(
            &baseline,
            &instance.exclusions,
            &instance.inclusions,
            instance.template_config,
        );
        let files =
            inspection::file_details(&applicable_baseline, &effective, &baseline, live.as_ref());
        let history = inspection::history(&self.instance_dir(&instance.id).join("sessions.jsonl"))?;
        let description = registry
            .templates
            .iter()
            .find(|template| template.id == instance.template_id)
            .and_then(|template| template.description.clone());
        Ok(WorkspaceDetails {
            info,
            files,
            history,
            description,
        })
    }
    pub fn rename(&self, name: &str, new_name: &str) -> Result<InstanceInfo> {
        Ok(self
            .rename_many(&[(name.to_owned(), new_name.to_owned())])?
            .remove(0))
    }

    pub fn rename_many(&self, pairs: &[(String, String)]) -> Result<Vec<InstanceInfo>> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let mut instances = Vec::new();
        for (name, new_name) in pairs {
            validate_name(new_name)?;
            ensure!(name != new_name, "instance {name} already exists");
            let instance = self.resolve_instance(&registry, name)?;
            registry.instances.remove(name);
            instances.push(instance);
        }
        for ((_, new_name), instance) in pairs.iter().zip(&instances) {
            validate_workspace_name(&registry, new_name)?;
            registry
                .instances
                .insert(new_name.clone(), instance.id.clone());
        }
        let infos = pairs
            .iter()
            .zip(&instances)
            .map(|((_, new_name), instance)| self.info(&registry, new_name, instance))
            .collect::<Result<Vec<_>>>()?;
        self.save_registry(&registry)?;
        for ((name, new_name), instance) in pairs.iter().zip(&instances) {
            self.log(&instance.id, "rename", &format!("{name} -> {new_name}"))?;
        }
        Ok(infos)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.remove_many(&[name.to_owned()])
    }

    pub fn remove_many(&self, names: &[String]) -> Result<()> {
        ensure_unique(names)?;
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let mut instances = Vec::new();
        for name in names {
            let instance = self.resolve_instance(&registry, name)?;
            ensure!(
                !registry.sessions.contains_key(&instance.id),
                "close the instance {name} before removing it"
            );
            instances.push(instance);
        }
        let ids: BTreeSet<_> = instances.iter().map(|instance| &instance.id).collect();
        let private_baselines: Vec<_> = registry
            .templates
            .iter()
            .filter(|template| {
                template
                    .owner
                    .as_ref()
                    .is_some_and(|owner| ids.contains(owner))
            })
            .map(|template| template.id.clone())
            .collect();
        for name in names {
            registry.instances.remove(name);
        }
        registry
            .templates
            .retain(|template| !private_baselines.contains(&template.id));
        self.save_registry(&registry)?;
        for instance in instances {
            fs::remove_dir_all(self.instance_dir(&instance.id))?;
        }
        sync_dir(&self.root.join("instances"))?;
        for id in private_baselines {
            remove_template_tree(&self.template_dir(&id))?;
        }
        sync_dir(&self.root.join("templates"))
    }
    fn log(&self, id: &str, event: &str, detail: &str) -> Result<()> {
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.instance_dir(id).join("sessions.jsonl"))?;
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        serde_json::to_writer(
            &mut log,
            &serde_json::json!({"version": VERSION, "timestamp": timestamp, "event": event, "detail": detail}),
        )?;
        log.write_all(b"\n")?;
        log.sync_all()?;
        Ok(())
    }
}

fn remove_template_tree(directory: &Path) -> Result<()> {
    let tree_path = directory.join("tree");
    if tree_path.is_dir() {
        let manifest = tree::scan(&tree_path)?;
        tree::remove_verified(&tree_path, &manifest, false)?;
    }
    fs::remove_dir_all(directory)?;
    Ok(())
}

fn ensure_unique(names: &[String]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for name in names {
        ensure!(seen.insert(name), "duplicate name: {name}");
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        name.split(':').all(|part| !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))),
        "invalid semantic name: {name}"
    );
    Ok(())
}

fn is_descendant(name: &str, namespace: &str) -> bool {
    name.strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with(':'))
}

fn validate_workspace_name(registry: &Registry, name: &str) -> Result<()> {
    ensure!(
        !registry.instances.contains_key(name),
        "instance {name} already exists"
    );
    for existing in registry.instances.keys() {
        ensure!(
            !is_descendant(name, existing),
            "workspace {existing} occupies that namespace; choose a container that is not a workspace"
        );
        ensure!(
            !is_descendant(existing, name),
            "namespace {name} already contains workspace {existing}; choose a leaf workspace name"
        );
    }
    Ok(())
}
fn normalize_paths(paths: Vec<String>) -> Result<Vec<String>> {
    let mut result = BTreeSet::new();
    for path in paths {
        let path = path.trim_end_matches('/');
        tree::valid_relative(path)?;
        result.insert(path.to_owned());
    }
    Ok(result.into_iter().collect())
}
fn read_template_config(directory: &Path, baseline: &Manifest) -> Result<Option<TemplateConfig>> {
    let Some((filename, entry)) = [
        TEMPLATE_CONFIG,
        LEGACY_TEMPLATE_CONFIG,
        ALTERNATE_TEMPLATE_CONFIG,
        OLD_TEMPLATE_CONFIG,
    ]
    .into_iter()
    .find_map(|filename| baseline.get(filename).map(|entry| (filename, entry))) else {
        return Ok(None);
    };
    let Entry::File { hash, size, .. } = entry else {
        bail!("{filename} must be a regular file");
    };
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(directory.join(filename))?;
    ensure!(
        file.metadata()?.is_file(),
        "{filename} must be a regular file"
    );
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == *size && blake3::hash(&bytes).to_hex().as_str() == hash,
        "{filename} changed during import"
    );
    let config = serde_yaml_ng::from_slice::<Option<TemplateConfig>>(&bytes)
        .with_context(|| format!("invalid template configuration in {filename}"))?
        .unwrap_or_default();
    check_version(config.version)?;
    Ok(Some(config))
}

fn matches_path(pattern: &str, path: &str) -> bool {
    if pattern.contains('/') {
        path == pattern
            || path
                .strip_prefix(pattern)
                .is_some_and(|rest| rest.starts_with('/'))
    } else {
        path.split('/').any(|part| part == pattern)
    }
}

fn filtered(
    manifest: &Manifest,
    exclusions: &[String],
    inclusions: &[String],
    omit_config: bool,
) -> Manifest {
    let mut selected = Manifest::new();
    for (path, entry) in manifest {
        if omit_config
            && [
                TEMPLATE_CONFIG,
                LEGACY_TEMPLATE_CONFIG,
                ALTERNATE_TEMPLATE_CONFIG,
                OLD_TEMPLATE_CONFIG,
            ]
            .iter()
            .any(|name| {
                path == *name
                    || path
                        .strip_prefix(name)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        {
            continue;
        }
        if exclusions.iter().any(|pattern| matches_path(pattern, path)) {
            continue;
        }
        if !inclusions.is_empty() && !inclusions.iter().any(|pattern| matches_path(pattern, path)) {
            continue;
        }
        selected.insert(path.clone(), entry.clone());
        // A selected nested file needs its original directory ancestors, even
        // when the allowlist names only the file itself.
        let mut relative = path.as_str();
        while let Some((parent, _)) = relative.rsplit_once('/') {
            if let Some(Entry::Directory { mode }) = manifest.get(parent) {
                selected
                    .entry(parent.to_owned())
                    .or_insert(Entry::Directory { mode: *mode });
            }
            relative = parent;
        }
    }
    selected
}
fn logical_size(manifest: &Manifest) -> u64 {
    manifest
        .values()
        .map(|entry| match entry {
            Entry::File { size, .. } => *size,
            _ => 0,
        })
        .sum()
}
fn same_content(baseline: Option<&Entry>, entry: &Entry) -> bool {
    matches!((baseline, entry), (Some(Entry::File { hash: base_hash, size: base_size, .. }), Entry::File { hash, size, .. }) if base_hash == hash && base_size == size)
}
fn stored_hashes(manifest: &Manifest, baseline: &Manifest) -> BTreeMap<String, u64> {
    manifest
        .iter()
        .filter_map(|(path, entry)| match entry {
            Entry::File { hash, size, .. } if !same_content(baseline.get(path), entry) => {
                Some((hash.clone(), *size))
            }
            _ => None,
        })
        .collect()
}
fn changes_from(previous: &Manifest, current: &Manifest) -> BTreeMap<String, Change> {
    let mut changes = BTreeMap::new();
    for (path, entry) in current {
        match previous.get(path) {
            None => {
                changes.insert(path.clone(), Change::Added(entry.clone()));
            }
            Some(old) if old != entry => {
                changes.insert(path.clone(), Change::Modified(entry.clone()));
            }
            _ => {}
        }
    }
    for path in previous.keys().filter(|path| !current.contains_key(*path)) {
        changes.insert(path.clone(), Change::Deleted);
    }
    changes
}
fn verify_content(path: &Path, expected_hash: &str, expected_size: u64) -> Result<()> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() == expected_size,
        "invalid stored content: {}",
        path.display()
    );
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(&mut file)?;
    ensure!(
        hasher.finalize().to_hex().as_str() == expected_hash,
        "corrupt stored content: {}",
        path.display()
    );
    Ok(())
}
fn detect_package_manager(
    directory: &Path,
    entries: &Manifest,
    explicit: Option<String>,
) -> Result<Option<String>> {
    if let Some(manager) = explicit {
        ensure!(
            !manager.trim().is_empty(),
            "package manager cannot be empty"
        );
        return Ok(Some(manager));
    }
    if !matches!(entries.get("package.json"), Some(Entry::File { .. })) {
        return Ok(None);
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join("package.json"))?;
    if let Ok(package) = serde_json::from_reader::<_, serde_json::Value>(file)
        && let Some(manager) = package
            .get("packageManager")
            .and_then(serde_json::Value::as_str)
    {
        return Ok(Some(manager.into()));
    }
    for (lockfile, manager) in [
        ("pnpm-lock.yaml", "pnpm"),
        ("package-lock.json", "npm"),
        ("yarn.lock", "yarn"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
    ] {
        if entries.contains_key(lockfile) {
            return Ok(Some(manager.into()));
        }
    }
    Ok(Some("pnpm".into()))
}
