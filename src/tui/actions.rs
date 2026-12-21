use crate::{builtin_language, prepare_environment, toolchain};
use anyhow::{Context, Result, ensure};
use benche::{Engine, FileInfo, GitCommit, InstanceInfo, ScaffoldSpec, TemplateInfo};
use std::{collections::BTreeMap, path::PathBuf};

pub(super) struct Snapshot {
    pub workspaces: Vec<InstanceInfo>,
    pub templates: Vec<TemplateInfo>,
    pub storage: PathBuf,
}

impl Snapshot {
    pub fn load(engine: &Engine, override_path: Option<&PathBuf>) -> Result<Self> {
        let storage = match override_path {
            Some(path) => path.clone(),
            None => match std::env::var_os("BENCHE_DATA_DIR") {
                Some(path) => path.into(),
                None => Engine::global_storage()?,
            },
        };
        Ok(Self {
            workspaces: engine.list_overview()?,
            templates: engine.templates()?,
            storage,
        })
    }
}

/// Index once in the reader thread. Expanding a directory or moving the
/// cursor should only walk visible branches, even with large excluded trees.
pub(super) struct SnapshotTree(BTreeMap<String, Vec<FileInfo>>);

impl SnapshotTree {
    fn new(files: Vec<FileInfo>) -> Self {
        let mut children: BTreeMap<String, Vec<FileInfo>> = BTreeMap::new();
        for file in files {
            let parent = file.path.rsplit_once('/').map_or("", |(parent, _)| parent);
            children.entry(parent.to_owned()).or_default().push(file);
        }
        for entries in children.values_mut() {
            // The snapshot is already sorted by path. Preserve that ordering within each group.
            entries.sort_by_key(|file| (file.state == "excluded", file.kind != "directory"));
        }
        Self(children)
    }

    pub fn children(&self, path: &str) -> &[FileInfo] {
        self.0.get(path).map_or(&[], Vec::as_slice)
    }
}

pub(super) struct CreateRequest {
    pub names: Vec<String>,
    pub template: Option<String>,
    pub scaffold: Option<ScaffoldSpec>,
    pub exclusions: Vec<String>,
    pub incognito: bool,
    pub paths: Vec<PathBuf>,
    pub install_tools: bool,
}

pub(super) enum Operation {
    Refresh,
    Inspect(String),
    GitLog(String),
    Create(CreateRequest),
    Open {
        names: Vec<String>,
        paths: Vec<PathBuf>,
        install_tools: bool,
    },
    Close(Vec<String>),
    Switch {
        name: String,
        path: PathBuf,
        install_tools: bool,
    },
    Rename(Vec<(String, String)>),
    Remove(Vec<String>),
    Import {
        sources: Vec<(String, PathBuf)>,
        exclusions: Vec<String>,
        manager: Option<String>,
    },
    Capture {
        names: Vec<String>,
        path: PathBuf,
    },
    RemoveTemplates(Vec<String>),
    Recover,
    MoveStorage(PathBuf),
    Setup {
        name: String,
        install_tools: bool,
    },
}

impl Operation {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Refresh => "Refreshing",
            Self::Inspect(_) => "Reading files",
            Self::GitLog(_) => "Reading Git log",
            Self::Create(_) => "Creating",
            Self::Open { .. } => "Opening",
            Self::Close(_) => "Saving",
            Self::Switch { .. } => "Switching workspace",
            Self::Rename(_) => "Renaming",
            Self::Remove(_) => "Removing",
            Self::Import { .. } => "Importing templates",
            Self::Capture { .. } => "Capturing templates",
            Self::RemoveTemplates(_) => "Removing templates",
            Self::Recover => "Recovering",
            Self::MoveStorage(_) => "Moving storage",
            Self::Setup { .. } => "Preparing environment",
        }
    }

    /// Toolchains can use the terminal for package-manager output and sudo.
    pub fn needs_terminal(&self, snapshot: &Snapshot) -> bool {
        let needs_setup = |name: &str| {
            snapshot
                .workspaces
                .iter()
                .any(|info| info.name == name && info.scaffold.is_some())
        };
        match self {
            Self::Create(request) => {
                request.scaffold.is_some()
                    || request.template.as_ref().is_some_and(|name| {
                        name.starts_with("builtin:")
                            || snapshot.templates.iter().any(|template| {
                                template.scaffold.is_some()
                                    && (template.name == *name
                                        || format!("{}@{}", template.name, template.revision)
                                            == *name)
                            })
                    })
            }
            Self::Open { names, .. } => names.iter().any(|name| needs_setup(name)),
            Self::Switch { name, .. } => needs_setup(name),
            Self::Setup { .. } => true,
            _ => false,
        }
    }
}

pub(super) enum Outcome {
    Message {
        text: String,
        workspace: Option<String>,
    },
    Files(String, Result<SnapshotTree>),
    GitLog(String, Result<Option<Vec<GitCommit>>>),
}

impl Outcome {
    fn message(text: impl Into<String>) -> Self {
        Self::Message {
            text: text.into(),
            workspace: None,
        }
    }
    fn workspace(text: impl Into<String>, name: String) -> Self {
        Self::Message {
            text: text.into(),
            workspace: Some(name),
        }
    }
}

pub(super) struct JobResult {
    pub engine: Option<Engine>,
    pub outcome: Result<Outcome>,
    pub snapshot: Option<Result<Snapshot>>,
}

pub(super) fn run(
    mut engine: Option<Engine>,
    override_path: Option<PathBuf>,
    op: Operation,
) -> JobResult {
    let inspect = matches!(op, Operation::Inspect(_) | Operation::GitLog(_));
    let outcome = (|| {
        if let Operation::MoveStorage(path) = op {
            ensure!(
                override_path.is_none() && std::env::var_os("BENCHE_DATA_DIR").is_none(),
                "storage migration requires the global store"
            );
            drop(engine.take());
            let result = Engine::configure_storage(&path);
            engine = Some(Engine::new(None)?);
            return Ok(Outcome::message(format!(
                "Storage moved to {}",
                crate::output::location(&result?)
            )));
        }
        if engine.is_none() {
            engine = Some(Engine::new(override_path.clone())?);
        }
        execute(engine.as_ref().context("store unavailable")?, op)
    })();
    let snapshot = if inspect {
        None
    } else {
        engine
            .as_ref()
            .map(|engine| Snapshot::load(engine, override_path.as_ref()))
    };
    JobResult {
        engine,
        outcome,
        snapshot,
    }
}

fn execute(engine: &Engine, op: Operation) -> Result<Outcome> {
    match op {
        Operation::Refresh => Ok(Outcome::message("Refreshed")),
        Operation::Inspect(name) => {
            let files = engine.snapshot_files(&name).map(SnapshotTree::new);
            Ok(Outcome::Files(name, files))
        }
        Operation::GitLog(name) => {
            let log = engine.git_log(&name);
            Ok(Outcome::GitLog(name, log))
        }
        Operation::Create(request) => {
            let spec = match request.scaffold {
                Some(spec) => Some(spec),
                None => {
                    builtin_language(engine, request.template.as_deref())?.map(ScaffoldSpec::new)
                }
            };
            let infos = if let Some(spec) = spec {
                if request.install_tools {
                    toolchain::ensure_tools(&spec, true)?;
                }
                engine.create_scaffold_many(
                    &request.names,
                    &spec,
                    request.exclusions,
                    request.incognito,
                    &request.paths,
                )?
            } else {
                engine.create_many(
                    &request.names,
                    request.template.as_deref(),
                    request.exclusions,
                    request.incognito,
                    &request.paths,
                )?
            };
            for info in &infos {
                prepare_environment(engine, info, request.install_tools)?;
            }
            let opened = infos.iter().filter(|info| info.state == "open").count();
            let message = if infos.len() == 1 {
                format!("Created {} · {}", infos[0].name, infos[0].state)
            } else {
                format!("Created {} workspaces · {opened} open", infos.len())
            };
            Ok(Outcome::workspace(message, request.names[0].clone()))
        }
        Operation::Open {
            names,
            paths,
            install_tools,
        } => {
            for name in &names {
                if let Some(spec) = engine.inspect(name)?.scaffold {
                    toolchain::ensure_tools(&spec, install_tools)?;
                }
            }
            let infos = engine.open_many(&names, &paths)?;
            for info in &infos {
                prepare_environment(engine, info, install_tools)?;
            }
            Ok(Outcome::workspace(
                format!("Opened {}", names.join(", ")),
                names[0].clone(),
            ))
        }
        Operation::Close(names) => {
            let infos = engine.close_many(&names)?;
            Ok(Outcome::message(format!(
                "Closed {} workspace{}",
                infos.len(),
                if infos.len() == 1 { "" } else { "s" }
            )))
        }
        Operation::Switch {
            name,
            path,
            install_tools,
        } => {
            if let Some(spec) = engine.inspect(&name)?.scaffold {
                toolchain::ensure_tools(&spec, install_tools)?;
            }
            let info = engine.switch(&name, &path)?;
            prepare_environment(engine, &info, install_tools)?;
            Ok(Outcome::workspace(format!("Switched to {name}"), name))
        }
        Operation::Rename(pairs) => {
            let infos = engine.rename_many(&pairs)?;
            Ok(Outcome::workspace(
                format!(
                    "Renamed {} workspace{}",
                    infos.len(),
                    if infos.len() == 1 { "" } else { "s" }
                ),
                infos[0].name.clone(),
            ))
        }
        Operation::Remove(names) => {
            engine.remove_many(&names)?;
            Ok(Outcome::message(format!(
                "Removed {} workspace{}",
                names.len(),
                if names.len() == 1 { "" } else { "s" }
            )))
        }
        Operation::Import {
            sources,
            exclusions,
            manager,
        } => {
            let infos = engine.template_add_many(&sources, exclusions, manager)?;
            Ok(Outcome::message(format!(
                "Imported {} template revision{}",
                infos.len(),
                if infos.len() == 1 { "" } else { "s" }
            )))
        }
        Operation::Capture { names, path } => {
            let infos = engine.template_create_many(&names, &path)?;
            Ok(Outcome::message(format!(
                "Captured {} template revision{}",
                infos.len(),
                if infos.len() == 1 { "" } else { "s" }
            )))
        }
        Operation::RemoveTemplates(names) => {
            engine.template_remove_many(&names)?;
            Ok(Outcome::message(format!(
                "Removed {} template revision{}",
                names.len(),
                if names.len() == 1 { "" } else { "s" }
            )))
        }
        Operation::Recover => Ok(Outcome::message(engine.recover()?.join(" · "))),
        Operation::Setup {
            name,
            install_tools,
        } => {
            let info = engine.inspect(&name)?;
            ensure!(
                info.state == "open" && info.scaffold.is_some(),
                "select an open scaffolded workspace"
            );
            prepare_environment(engine, &info, install_tools)?;
            Ok(Outcome::message(format!("Environment ready · {name}")))
        }
        Operation::MoveStorage(_) => unreachable!(),
    }
}
