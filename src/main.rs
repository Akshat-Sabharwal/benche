mod inline_inspector;
mod inline_terminal;
mod output;
mod palette;
mod scaffold_form;
mod template_tree;
mod toolchain;
mod tui;
mod workspace_tree;

use anyhow::{Context, Result, ensure};
use benche::{Engine, InstanceInfo, Language, ScaffoldSpec};
use clap::{CommandFactory, Parser, Subcommand, ValueHint};
use clap_complete::{ArgValueCompleter, CompleteEnv, CompletionCandidate};
use output::{FileViewOptions, InspectView};
use std::{
    ffi::{OsStr, OsString},
    io::{self, IsTerminal},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "benche",
    version,
    about = "Manage local development workspaces"
)]
struct Cli {
    /// Override the local data store.
    #[arg(long, global = true, value_hint = ValueHint::DirPath)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Create a workspace from a template or start with an empty workspace.
    ///
    /// A single workspace opens in an available empty directory. Populated
    /// directories and multiple names without paths create closed workspaces.
    Create {
        #[arg(value_name = "name", required = true)]
        names: Vec<String>,
        /// Saved template or built-in language starter with default settings.
        #[arg(long, add = ArgValueCompleter::new(complete_create_templates))]
        template: Option<String>,
        /// Create a disposable workspace and open it immediately.
        #[arg(long)]
        incognito: bool,
        /// Target directories, one per workspace opened (repeatable).
        #[arg(long = "path", value_hint = ValueHint::DirPath)]
        paths: Vec<PathBuf>,
        #[arg(
            long = "exclude",
            help = "Omit matching names or relative paths from saved workspaces (repeatable)"
        )]
        exclusions: Vec<String>,
        /// Install missing tools for the selected starter.
        #[arg(long)]
        install_tools: bool,
    },
    /// Configure a new language project using an interactive form.
    Scaffold {
        name: String,
        /// Select a language before entering the form.
        #[arg(long, value_parser = ["go", "rust", "cpp", "c", "js", "java", "python"])]
        language: Option<String>,
        /// Open in this directory instead of the current directory.
        #[arg(long, value_hint = ValueHint::DirPath)]
        path: Option<PathBuf>,
        /// Create the starter with its default settings and bypass the form.
        #[arg(long)]
        defaults: bool,
        /// Create a disposable workspace and open it immediately.
        #[arg(long)]
        incognito: bool,
        /// Install missing tools for the selected starter.
        #[arg(long)]
        install_tools: bool,
    },
    /// Recreate the current scaffolded project's development environment.
    Setup {
        #[arg(long)]
        install_tools: bool,
    },
    /// Open a saved workspace in an empty directory.
    Open {
        #[arg(value_name = "name", required = true, add = ArgValueCompleter::new(complete_instances))]
        names: Vec<String>,
        /// Target directories, in the same order as the workspace names.
        #[arg(long = "path", value_hint = ValueHint::DirPath)]
        paths: Vec<PathBuf>,
        /// Install tools needed by scaffolded workspaces.
        #[arg(long)]
        install_tools: bool,
    },
    /// Save the active workspace and clear its working files.
    Close {
        /// Close named workspaces, or the workspace in the current directory.
        #[arg(value_name = "name", add = ArgValueCompleter::new(complete_instances))]
        names: Vec<String>,
    },
    /// Save the current workspace and open another in its directory.
    Switch {
        #[arg(value_name = "name", add = ArgValueCompleter::new(complete_instances))]
        name: String,
        #[arg(long)]
        install_tools: bool,
    },
    /// List workspaces and their current status.
    Ls {
        /// List the contents of this semantic space.
        #[arg(value_name = "spacename", add = ArgValueCompleter::new(complete_spaces))]
        spaces: Vec<String>,
        /// List all levels of the namespace hierarchy.
        #[arg(long)]
        tree: bool,
        /// Output machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect workspace files, configuration and history.
    Inspect {
        #[arg(value_name = "name", required = true, add = ArgValueCompleter::new(complete_instances))]
        names: Vec<String>,
        /// Select a focused inspection section.
        #[arg(long, value_enum, default_value = "summary")]
        view: InspectView,
        /// Expand the file tree to this depth (0 for all levels).
        #[arg(long)]
        depth: Option<usize>,
        /// Inspect a specific relative file or directory branch.
        #[arg(long)]
        branch: Option<String>,
        /// Hide files and directories omitted by the workspace's save policy.
        #[arg(long)]
        hide_excluded: bool,
        /// Output machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Rename a workspace while preserving its identity and contents.
    Rename {
        /// Alternating existing and new workspace names.
        #[arg(value_name = "old-name new-name", num_args = 2.., required = true, add = ArgValueCompleter::new(complete_instances))]
        names: Vec<String>,
    },
    /// Permanently remove a closed workspace.
    Rm {
        #[arg(value_name = "name", required = true, add = ArgValueCompleter::new(complete_instances))]
        names: Vec<String>,
    },
    /// Resolve interrupted opens or closes and safely resume pending cleanup.
    Recover,
    /// Import, list or remove reusable templates.
    Template {
        #[command(subcommand)]
        command: TemplateCommand,
    },
    /// Configure global Benche settings.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Show the global storage location or move the store to a new location.
    Storage {
        #[arg(value_hint = ValueHint::DirPath)]
        path: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum TemplateCommand {
    /// Import a new immutable template revision from a source directory.
    Add {
        /// Name of the template to register.
        #[arg(value_name = "name")]
        name: String,
        /// Existing directory containing the template files.
        #[arg(value_name = "src-dir", value_hint = ValueHint::DirPath)]
        src_dir: PathBuf,
        /// Additional name and source directory pairs.
        #[arg(value_name = "name src-dir")]
        others: Vec<OsString>,
        #[arg(
            long = "exclude",
            help = "Omit matching names or relative paths from the template (repeatable)"
        )]
        exclusions: Vec<String>,
        #[arg(
            long,
            help = "Override the package manager selected in the template config"
        )]
        package_manager: Option<String>,
    },
    /// Save the current open project's files as a new template revision.
    Create {
        /// Name for the reusable template.
        #[arg(value_name = "name", required = true, add = ArgValueCompleter::new(complete_template_names))]
        names: Vec<String>,
    },
    /// List built-in starters and saved templates, or the contents of a saved group.
    Ls {
        #[arg(value_name = "group", add = ArgValueCompleter::new(complete_template_groups))]
        group: Option<String>,
    },
    /// Remove an unused template revision.
    Rm {
        #[arg(value_name = "name", required = true, add = ArgValueCompleter::new(complete_templates))]
        names: Vec<String>,
    },
}

fn completion_data_dir() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    let mut data_dir = None;
    while let Some(arg) = args.next() {
        if arg == "--data-dir" {
            data_dir = args.next().map(PathBuf::from);
        } else if let Some(value) = arg.to_str().and_then(|arg| arg.strip_prefix("--data-dir=")) {
            data_dir = Some(PathBuf::from(value));
        }
    }
    data_dir
}

fn complete_instances(current: &OsStr) -> Vec<CompletionCandidate> {
    let Ok((instances, _)) = Engine::completion_names(completion_data_dir()) else {
        return vec![];
    };
    matching_candidates(instances, current)
}

fn complete_spaces(current: &OsStr) -> Vec<CompletionCandidate> {
    let Ok((instances, _)) = Engine::completion_names(completion_data_dir()) else {
        return vec![];
    };
    let mut spaces = std::collections::BTreeSet::new();
    for name in instances {
        for (index, _) in name.match_indices(':') {
            spaces.insert(name[..index].to_owned());
        }
    }
    matching_candidates(spaces.into_iter().collect(), current)
}

fn complete_create_templates(current: &OsStr) -> Vec<CompletionCandidate> {
    let mut names = Engine::completion_names(completion_data_dir())
        .map(|(_, templates)| templates)
        .unwrap_or_default();
    for language in Language::ALL {
        names.push(format!("builtin:{}", language.name()));
        if !names.iter().any(|name| name == language.name()) {
            names.push(language.name().into());
        }
    }
    names.push("builtin".into());
    matching_candidates(names, current)
}

fn complete_template_groups(current: &OsStr) -> Vec<CompletionCandidate> {
    let Ok((_, templates)) = Engine::completion_names(completion_data_dir()) else {
        return vec![];
    };
    let mut groups = std::collections::BTreeSet::new();
    for name in templates {
        for (index, _) in name.match_indices(':') {
            groups.insert(name[..index].to_owned());
        }
    }
    matching_candidates(groups.into_iter().collect(), current)
}

fn complete_templates(current: &OsStr) -> Vec<CompletionCandidate> {
    let Ok((_, templates)) = Engine::completion_names(completion_data_dir()) else {
        return vec![];
    };
    matching_candidates(templates, current)
}

fn complete_template_names(current: &OsStr) -> Vec<CompletionCandidate> {
    let Ok((_, templates)) = Engine::completion_names(completion_data_dir()) else {
        return vec![];
    };
    matching_candidates(
        templates
            .into_iter()
            .filter(|name| name != "empty" && !name.contains('@'))
            .collect(),
        current,
    )
}

fn matching_candidates(names: Vec<String>, current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return vec![];
    };
    names
        .into_iter()
        .filter(|name| name.starts_with(current))
        .map(CompletionCandidate::new)
        .collect()
}

fn opening_paths(names: &[String], mut paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    if names.len() == 1 && paths.is_empty() {
        paths.push(std::env::current_dir()?);
    }
    ensure!(
        paths.len() == names.len(),
        "provide one --path per workspace, in name order"
    );
    Ok(paths)
}

fn prepare_environment(engine: &Engine, info: &InstanceInfo, install_tools: bool) -> Result<()> {
    if let (Some(spec), Some(_)) = (&info.scaffold, &info.path) {
        println!("Preparing {} environment…", spec.language.label());
        engine.with_open_workspace(&info.name, |path| toolchain::setup(spec, path, install_tools)).with_context(|| {
            format!("workspace {} is open; retry environment setup from its root with benche setup --install-tools", info.name)
        })?;
        output::success("Environment ready", &info.name, None);
    }
    Ok(())
}

fn created(info: &InstanceInfo) {
    let detail = info.path.as_ref().map_or_else(
        || "closed".into(),
        |path| format!("open · {}", output::location(path)),
    );
    output::success(
        if info.incognito {
            "Created temporary workspace"
        } else {
            "Created workspace"
        },
        &info.name,
        Some(&detail),
    );
}

fn builtin_language(engine: &Engine, template: Option<&str>) -> Result<Option<Language>> {
    let Some(template) = template else {
        return Ok(None);
    };
    if template == "builtin" {
        return Ok(Some(Language::Js));
    }
    if template.starts_with("builtin:") {
        return Ok(Some(
            Language::from_name(template).context("unknown built-in language")?,
        ));
    }
    if let Some(language) = Language::from_name(template)
        && !engine.templates()?.iter().any(|info| info.name == template)
    {
        return Ok(Some(language));
    }
    Ok(None)
}

fn create_builtin(
    engine: &Engine,
    names: &[String],
    spec: &ScaffoldSpec,
    exclusions: Vec<String>,
    incognito: bool,
    paths: &[PathBuf],
    install_tools: bool,
) -> Result<Vec<InstanceInfo>> {
    if install_tools {
        toolchain::ensure_tools(spec, true)?;
    }
    output::progress("Creating workspaces…", || {
        engine.create_scaffold_many(names, spec, exclusions, incognito, paths)
    })
}

fn report_created(engine: &Engine, infos: Vec<InstanceInfo>, install_tools: bool) -> Result<()> {
    for info in infos {
        created(&info);
        prepare_environment(engine, &info, install_tools)?;
    }
    Ok(())
}

fn run() -> Result<()> {
    // Shells register a completion function through this environment-only
    // protocol. Completing a line never runs a workspace command.
    CompleteEnv::with_factory(Cli::command)
        .var("BENCHE_COMPLETE")
        .bin("benche")
        .completer("benche")
        .complete();
    let cli = Cli::parse();
    let Some(command) = cli.command else {
        return tui::run(cli.data_dir);
    };
    if let Command::Config {
        command: ConfigCommand::Storage { path },
    } = &command
    {
        anyhow::ensure!(
            cli.data_dir.is_none(),
            "config storage manages the global store; omit --data-dir"
        );
        if let Some(path) = path {
            let destination =
                output::progress("Moving storage…", || Engine::configure_storage(path))?;
            output::success("Storage configured", &output::location(&destination), None);
        } else {
            println!(
                "{}",
                output::safe(&output::location(&Engine::global_storage()?))
            );
        }
        return Ok(());
    }
    let engine = Engine::new(cli.data_dir)?;
    match command {
        Command::Create {
            names,
            template,
            incognito,
            paths,
            exclusions,
            install_tools,
        } => {
            // Single creation opens in CWD. Multiple names with no paths
            // retain the existing batch behavior of creating saved workspaces.
            let paths = if names.len() > 1 && paths.is_empty() && !incognito {
                Vec::new()
            } else {
                opening_paths(&names, paths)?
            };
            let infos = if let Some(language) = builtin_language(&engine, template.as_deref())? {
                create_builtin(
                    &engine,
                    &names,
                    &ScaffoldSpec::new(language),
                    exclusions,
                    incognito,
                    &paths,
                    install_tools,
                )?
            } else {
                output::progress("Creating workspaces…", || {
                    engine.create_many(&names, template.as_deref(), exclusions, incognito, &paths)
                })?
            };
            report_created(&engine, infos, install_tools)?;
        }
        Command::Scaffold {
            name,
            language,
            path,
            defaults,
            incognito,
            install_tools,
        } => {
            let names = [name];
            let paths = opening_paths(&names, path.into_iter().collect())?;
            let language = language.as_deref().and_then(Language::from_name);
            let Some((spec, install_tools, incognito)) =
                scaffold_form::run(&names[0], language, defaults, install_tools, incognito)?
            else {
                println!("Cancelled");
                return Ok(());
            };
            let infos = create_builtin(
                &engine,
                &names,
                &spec,
                vec![],
                incognito,
                &paths,
                install_tools,
            )?;
            report_created(&engine, infos, install_tools)?;
        }
        Command::Open {
            names,
            paths,
            install_tools,
        } => {
            let paths = opening_paths(&names, paths)?;
            for name in &names {
                if let Some(spec) = engine.inspect(name)?.scaffold {
                    toolchain::ensure_tools(&spec, install_tools)?;
                }
            }
            for info in
                output::progress("Opening workspaces…", || engine.open_many(&names, &paths))?
            {
                let location = info.path.as_ref().map(|path| output::location(path));
                output::success("Opened", &info.name, location.as_deref());
                prepare_environment(&engine, &info, install_tools)?;
            }
        }
        Command::Setup { install_tools } => {
            let cwd = std::env::current_dir()?.canonicalize()?;
            let info = engine
                .list_overview()?
                .into_iter()
                .find(|info| info.state == "open" && info.path.as_ref() == Some(&cwd))
                .context("run benche setup in the root of an open workspace")?;
            ensure!(
                info.scaffold.is_some(),
                "workspace has no built-in scaffold environment"
            );
            prepare_environment(&engine, &info, install_tools)?;
        }
        Command::Close { names } => {
            let infos = output::progress("Saving workspaces…", || {
                if names.is_empty() {
                    Ok(vec![engine.close(&std::env::current_dir()?)?])
                } else {
                    engine.close_many(&names)
                }
            })?;
            for info in infos {
                if info.incognito {
                    output::success("Discarded temporary workspace", &info.name, None);
                } else {
                    output::success(
                        "Saved and closed",
                        &info.name,
                        Some(&format!("{} stored delta", output::size(info.stored_size))),
                    );
                }
            }
        }
        Command::Switch {
            name,
            install_tools,
        } => {
            if let Some(spec) = engine.inspect(&name)?.scaffold {
                toolchain::ensure_tools(&spec, install_tools)?;
            }
            let info = output::progress("Switching workspace…", || {
                engine.switch(&name, &std::env::current_dir()?)
            })?;
            let location = info.path.as_ref().map(|path| output::location(path));
            output::success("Opened", &info.name, location.as_deref());
            prepare_environment(&engine, &info, install_tools)?;
        }
        Command::Ls { spaces, tree, json } => {
            let instances = engine.list_under_many(&spaces, json)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&instances)?);
            } else if spaces.is_empty() {
                output::workspaces(&instances, tree, None);
            } else {
                for (index, space) in spaces.iter().enumerate() {
                    if spaces.len() > 1 {
                        if index > 0 {
                            println!();
                        }
                        output::heading(space);
                    }
                    let scoped: Vec<_> = instances
                        .iter()
                        .filter(|info| {
                            info.name
                                .strip_prefix(space)
                                .is_some_and(|rest| rest.starts_with(':'))
                        })
                        .cloned()
                        .collect();
                    output::workspaces(&scoped, tree, Some(space));
                }
            }
        }
        Command::Inspect {
            names,
            view,
            depth,
            branch,
            hide_excluded,
            json,
        } => {
            let mut details = engine.inspect_many(&names)?;
            let mut file_options = FileViewOptions {
                depth,
                branch,
                hide_excluded,
            };
            for item in &mut details {
                file_options.select(&mut item.files)?;
            }
            if json {
                let values = details.iter().map(|details| {
                    Ok(match view {
                        InspectView::Summary => serde_json::to_value(details)?,
                        InspectView::Overview => serde_json::to_value(&details.info)?,
                        InspectView::Files => serde_json::to_value(&details.files)?,
                        InspectView::Config => {
                            serde_json::json!({"package_manager": details.info.package_manager, "inclusions": details.info.inclusions, "exclusions": details.info.exclusions, "template_config_excluded": details.info.template_config_excluded, "scaffold": details.info.scaffold})
                        }
                        InspectView::History => serde_json::to_value(&details.history)?,
                    })
                }).collect::<Result<Vec<_>>>()?;
                if values.len() == 1 {
                    println!("{}", serde_json::to_string_pretty(&values[0])?);
                } else {
                    println!("{}", serde_json::to_string_pretty(&values)?);
                }
            } else if details.len() == 1
                && matches!(view, InspectView::Summary | InspectView::Files)
                && inline_terminal::available()
            {
                inline_inspector::run(&details[0], view, &file_options)?;
            } else {
                for (index, details) in details.iter().enumerate() {
                    if index > 0 {
                        println!();
                    }
                    output::inspect(details, view, &file_options);
                }
            }
        }
        Command::Rename { names } => {
            ensure!(
                names.len() % 2 == 0,
                "provide an old name and new name for each workspace"
            );
            let pairs: Vec<_> = names
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| (pair[0].clone(), pair[1].clone()))
                .collect();
            engine.rename_many(&pairs)?;
            for (name, new_name) in pairs {
                output::success("Renamed", &format!("{name} → {new_name}"), None);
            }
        }
        Command::Rm { names } => {
            output::progress("Removing workspaces…", || engine.remove_many(&names))?;
            for name in names {
                output::success("Removed", &name, None);
            }
        }
        Command::Recover => {
            let messages =
                output::progress("Checking interrupted operations…", || engine.recover())?;
            for message in messages {
                if message == "No pending operations" {
                    output::success("Recovery", &message, None);
                } else {
                    output::success("Recovered", &message, None);
                }
            }
        }
        Command::Template { command } => match command {
            TemplateCommand::Add {
                name,
                src_dir,
                others,
                exclusions,
                package_manager,
            } => {
                ensure!(
                    others.len() % 2 == 0,
                    "provide a name and source directory for each template"
                );
                let mut sources = vec![(name, src_dir)];
                for pair in others.as_chunks::<2>().0 {
                    let name = pair[0]
                        .to_str()
                        .ok_or_else(|| anyhow::anyhow!("template names must be UTF-8"))?;
                    sources.push((name.to_owned(), PathBuf::from(&pair[1])));
                }
                let templates = output::progress("Importing templates…", || {
                    engine.template_add_many(&sources, exclusions, package_manager)
                })?;
                for template in templates {
                    output::success(
                        "Added template",
                        &format!("{}@{}", template.name, template.revision),
                        Some(&output::size(template.logical_size)),
                    );
                }
            }
            TemplateCommand::Create { names } => {
                let target = std::env::current_dir()?;
                let templates = output::progress("Capturing templates…", || {
                    engine.template_create_many(&names, &target)
                })?;
                for template in templates {
                    output::success(
                        "Created template",
                        &format!("{}@{}", template.name, template.revision),
                        Some(&output::size(template.logical_size)),
                    );
                }
            }
            TemplateCommand::Ls { group } => {
                let templates = engine.templates()?;
                let level = template_tree::TemplateLevel::new(&templates, group.as_deref());
                if let Some(group) = &group {
                    ensure!(
                        !level.groups.is_empty() || !level.revisions.is_empty(),
                        "unknown template group {group}"
                    );
                    output::heading(&format!("Saved templates in {group}"));
                } else {
                    output::builtin_templates();
                }
                output::templates(level);
            }
            TemplateCommand::Rm { names } => {
                output::progress("Removing templates…", || {
                    engine.template_remove_many(&names)
                })?;
                for name in names {
                    output::success("Removed template", &name, None);
                }
            }
        },
        Command::Config { .. } => unreachable!(),
    }
    Ok(())
}

fn main() -> ExitCode {
    let spacing = io::stdout().is_terminal() && std::env::var_os("BENCHE_COMPLETE").is_none();
    if spacing {
        println!();
    }
    let result = match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
                eprintln!(
                    "\x1b[{}mError\x1b[0m: {error:#}",
                    palette::FAILURE.ansi(true)
                );
            } else {
                eprintln!("Error: {error:#}");
            }
            ExitCode::FAILURE
        }
    };
    if spacing {
        println!();
    }
    result
}
