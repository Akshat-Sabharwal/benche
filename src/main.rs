mod inline_inspector;
mod inline_terminal;
mod output;
mod palette;
mod workspace_tree;

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand, ValueHint};
use clap_complete::{ArgValueCompleter, CompleteEnv, CompletionCandidate};
use devspace::Engine;
use output::{FileViewOptions, InspectView};
use std::{
    ffi::OsStr,
    io::{self, IsTerminal},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "devspace",
    version,
    about = "Manage local development workspaces"
)]
struct Cli {
    /// Override the local data store.
    #[arg(long, global = true, value_hint = ValueHint::DirPath)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a workspace from a template or adopt an existing project.
    Create {
        name: String,
        #[arg(long, add = ArgValueCompleter::new(complete_templates))]
        template: Option<String>,
        #[arg(
            long,
            help = "Open immediately; without a template, adopt a non-empty current directory as the baseline"
        )]
        open: bool,
        /// Create a disposable workspace and open it immediately.
        #[arg(long)]
        incognito: bool,
        #[arg(
            long = "exclude",
            help = "Omit matching names or relative paths from saved workspaces (repeatable)"
        )]
        exclusions: Vec<String>,
    },
    /// Open a saved workspace in an empty directory.
    Open {
        #[arg(add = ArgValueCompleter::new(complete_instances))]
        name: String,
        #[arg(long, value_hint = ValueHint::DirPath)]
        path: Option<PathBuf>,
    },
    /// Save the active workspace and clear its working files.
    Close,
    /// List workspaces and their current status.
    Ls {
        /// List the contents of this semantic space.
        #[arg(value_name = "spacename", add = ArgValueCompleter::new(complete_spaces))]
        space: Option<String>,
        /// List all levels of the namespace hierarchy.
        #[arg(long)]
        tree: bool,
        /// Output machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect workspace files, declared services, configuration and history.
    Inspect {
        #[arg(add = ArgValueCompleter::new(complete_instances))]
        name: String,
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
        #[arg(add = ArgValueCompleter::new(complete_instances))]
        name: String,
        new_name: String,
    },
    /// Permanently remove a closed workspace.
    Rm {
        #[arg(add = ArgValueCompleter::new(complete_instances))]
        name: String,
    },
    /// Resolve interrupted opens or closes and safely resume pending cleanup.
    Recover,
    /// Import, list or remove reusable templates.
    Template {
        #[command(subcommand)]
        command: TemplateCommand,
    },
    /// Configure global Devspace settings.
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
        #[arg(value_name = "name", add = ArgValueCompleter::new(complete_template_names))]
        name: String,
    },
    /// List available template revisions and policies.
    Ls,
    /// Remove an unused template revision.
    Rm {
        #[arg(add = ArgValueCompleter::new(complete_templates))]
        name: String,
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

fn run() -> Result<()> {
    // Shells register a completion function through this environment-only
    // protocol. Completing a line never runs a workspace command.
    CompleteEnv::with_factory(Cli::command)
        .var("DEVSPACE_COMPLETE")
        .bin("devspace")
        .completer("devspace")
        .complete();
    let cli = Cli::parse();
    if let Command::Config {
        command: ConfigCommand::Storage { path },
    } = &cli.command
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
    match cli.command {
        Command::Create {
            name,
            template,
            open,
            incognito,
            exclusions,
        } => {
            let cwd = std::env::current_dir()?;
            let info = output::progress(format!("Creating {name}…"), || {
                engine.create(
                    &name,
                    template.as_deref(),
                    exclusions,
                    open || incognito,
                    incognito,
                    &cwd,
                )
            })?;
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
        Command::Open { name, path } => {
            let target = match path {
                Some(path) => path,
                None => std::env::current_dir()?,
            };
            let info =
                output::progress(format!("Opening {name}…"), || engine.open(&name, &target))?;
            let location = info.path.as_ref().map(|path| output::location(path));
            output::success("Opened", &info.name, location.as_deref());
        }
        Command::Close => {
            let target = std::env::current_dir()?;
            let info = output::progress("Saving workspace…", || engine.close(&target))?;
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
        Command::Ls { space, tree, json } => {
            let instances = engine.list_under(space.as_deref(), json)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&instances)?);
            } else {
                output::workspaces(&instances, tree, space.as_deref());
            }
        }
        Command::Inspect {
            name,
            view,
            depth,
            branch,
            hide_excluded,
            json,
        } => {
            let mut details = engine.inspect_details(&name)?;
            let mut file_options = FileViewOptions {
                depth,
                branch,
                hide_excluded,
            };
            file_options.select(&mut details.files)?;
            if json {
                let value = match view {
                    InspectView::Summary => serde_json::to_value(&details)?,
                    InspectView::Overview => serde_json::to_value(&details.info)?,
                    InspectView::Files => serde_json::to_value(&details.files)?,
                    InspectView::Services => serde_json::to_value(&details.infrastructure)?,
                    InspectView::Config => {
                        serde_json::json!({"package_manager": details.info.package_manager, "inclusions": details.info.inclusions, "exclusions": details.info.exclusions, "template_config_excluded": details.info.template_config_excluded})
                    }
                    InspectView::History => serde_json::to_value(&details.history)?,
                };
                println!("{}", serde_json::to_string_pretty(&value)?);
            } else if matches!(view, InspectView::Summary | InspectView::Files)
                && inline_terminal::available()
            {
                inline_inspector::run(&details, view, &file_options)?;
            } else {
                output::inspect(&details, view, &file_options);
            }
        }
        Command::Rename { name, new_name } => {
            engine.rename(&name, &new_name)?;
            output::success("Renamed", &format!("{name} → {new_name}"), None);
        }
        Command::Rm { name } => {
            output::progress(format!("Removing {name}…"), || engine.remove(&name))?;
            output::success("Removed", &name, None);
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
                exclusions,
                package_manager,
            } => {
                let template = output::progress(format!("Importing {name}…"), || {
                    engine.template_add(&name, &src_dir, exclusions, package_manager)
                })?;
                output::success(
                    "Added template",
                    &format!("{}@{}", template.name, template.revision),
                    Some(&output::size(template.logical_size)),
                );
            }
            TemplateCommand::Create { name } => {
                let target = std::env::current_dir()?;
                let template = output::progress(format!("Capturing {name}…"), || {
                    engine.template_create(&name, &target)
                })?;
                output::success(
                    "Created template",
                    &format!("{}@{}", template.name, template.revision),
                    Some(&output::size(template.logical_size)),
                );
            }
            TemplateCommand::Ls => output::templates(&engine.templates()?),
            TemplateCommand::Rm { name } => {
                output::progress(format!("Removing template {name}…"), || {
                    engine.template_remove(&name)
                })?;
                output::success("Removed template", &name, None);
            }
        },
        Command::Config { .. } => unreachable!(),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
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
    }
}
