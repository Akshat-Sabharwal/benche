use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand, ValueHint};
use clap_complete::{ArgValueCompleter, CompleteEnv, CompletionCandidate, Shell, env::Shells};
use comfy_table::{
    Attribute, Cell, CellAlignment, Color, ContentArrangement, Table, presets::UTF8_FULL_CONDENSED,
};
use devspace::{Engine, InstanceInfo, TemplateInfo};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    io::{self, IsTerminal, Write},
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
        /// Group workspaces by namespace.
        #[arg(long)]
        tree: bool,
        /// Output machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show workspace details, storage sizes and file policy.
    Inspect {
        #[arg(add = ArgValueCompleter::new(complete_instances))]
        name: String,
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
    /// Generate tab completion for the selected shell.
    Completions { shell: Shell },
    /// Import, list or remove reusable templates.
    Template {
        #[command(subcommand)]
        command: TemplateCommand,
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

fn complete_templates(current: &OsStr) -> Vec<CompletionCandidate> {
    let Ok((_, templates)) = Engine::completion_names(completion_data_dir()) else {
        return vec![];
    };
    matching_candidates(templates, current)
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

fn generate_completions(shell: Shell) -> Result<()> {
    let shells = Shells::builtins();
    let name = shell.to_string();
    let generator = shells.completer(&name).context("unsupported shell")?;
    let mut stdout = io::stdout().lock();
    generator.write_registration(
        "DEVSPACE_COMPLETE",
        "devspace",
        "devspace",
        "devspace",
        &mut stdout,
    )?;
    // Zsh also loads the generated script as an autoloaded _devspace function.
    // Complete the current word on the first invocation of that function.
    if shell == Shell::Zsh {
        writeln!(
            stdout,
            "\nif [[ ${{funcstack[1]}} == _devspace ]]; then\n    _clap_dynamic_completer_devspace \"$@\"\nfi"
        )?;
    }
    Ok(())
}

fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB"] {
        if n < 1024.0 {
            break;
        }
        n /= 1024.0;
        unit = next;
    }
    if unit == "B" {
        format!("{bytes} B")
    } else {
        format!("{n:.1} {unit}")
    }
}

fn styled() -> bool {
    io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn table(headers: &[&str]) -> Table {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic);
    table.set_header(
        headers
            .iter()
            .map(|header| {
                let cell = Cell::new(header);
                if styled() {
                    cell.add_attribute(Attribute::Bold).fg(Color::Cyan)
                } else {
                    cell
                }
            })
            .collect::<Vec<_>>(),
    );
    table
}

fn status(state: &str) -> Cell {
    let (name, color) = match state {
        "open" => ("Open", Color::Green),
        "closed" => ("Closed", Color::DarkGrey),
        "disposed" => ("Disposed", Color::DarkGrey),
        "opening" => ("Opening", Color::Yellow),
        "saving" => ("Saving", Color::Yellow),
        "snapshot_ready" => ("Snapshot ready", Color::Yellow),
        "cleanup_pending" => ("Cleanup pending", Color::Yellow),
        other => (other, Color::Yellow),
    };
    let cell = Cell::new(name);
    if styled() {
        cell.fg(color).add_attribute(Attribute::Bold)
    } else {
        cell
    }
}

fn amount(bytes: u64) -> Cell {
    Cell::new(size(bytes)).set_alignment(CellAlignment::Right)
}

fn baseline(info: &InstanceInfo) -> String {
    if info.adopted_baseline {
        "Adopted directory".into()
    } else {
        info.template.clone()
    }
}

fn join_or_none(values: &[String]) -> String {
    if values.is_empty() {
        "—".into()
    } else {
        values.join(", ")
    }
}

fn show_workspace(title: &str, info: &InstanceInfo) {
    println!("{title} · {}", info.name);
    let mut table = table(&["Property", "Value"]);
    table.add_row([Cell::new("Status"), status(&info.state)]);
    table.add_row(["Baseline".into(), baseline(info)]);
    table.add_row([
        "Working directory".into(),
        info.path
            .as_ref()
            .map_or("—".into(), |path| path.display().to_string()),
    ]);
    table.add_row(["Logical size".into(), size(info.logical_size)]);
    table.add_row(["Stored delta".into(), size(info.stored_size)]);
    table.add_row([
        "Mode",
        if info.incognito {
            "Incognito"
        } else {
            "Persistent"
        },
    ]);
    if let Some(manager) = &info.package_manager {
        table.add_row(["Package manager", manager]);
    }
    if !info.inclusions.is_empty() {
        table.add_row(["Included only".into(), info.inclusions.join(", ")]);
    }
    if !info.exclusions.is_empty() {
        table.add_row(["Excluded on reopen".into(), info.exclusions.join(", ")]);
    }
    if info.template_config_excluded {
        table.add_row(["Template config", "devspace.yaml (template only)"]);
    }
    table.add_row(["Instance ID", &info.id]);
    println!("{table}");
}

fn workspace_row(name: String, info: &InstanceInfo) -> Vec<Cell> {
    vec![
        Cell::new(name),
        status(&info.state),
        Cell::new(baseline(info)),
        amount(info.logical_size),
        amount(info.stored_size),
        Cell::new(
            info.path
                .as_ref()
                .map_or("—".into(), |path| path.display().to_string()),
        ),
    ]
}

fn show_workspaces(instances: &[InstanceInfo], tree: bool) {
    if instances.is_empty() {
        println!("No workspaces. Run devspace create <name> to get started.");
        return;
    }
    println!(
        "Workspaces · {} total, {} open",
        instances.len(),
        instances.iter().filter(|info| info.state == "open").count()
    );
    let mut table = table(&[
        "Workspace",
        "Status",
        "Baseline",
        "Logical",
        "Delta",
        "Working directory",
    ]);
    let mut shown_groups = BTreeSet::new();
    for info in instances {
        if tree {
            let parts: Vec<_> = info.name.split(':').collect();
            for depth in 0..parts.len().saturating_sub(1) {
                if shown_groups.insert(parts[..=depth].join(":")) {
                    let group = Cell::new(format!("{}▸ {}", "  ".repeat(depth), parts[depth]));
                    let group = if styled() {
                        group.add_attribute(Attribute::Bold).fg(Color::Cyan)
                    } else {
                        group
                    };
                    table.add_row([
                        group,
                        Cell::new("Namespace"),
                        Cell::new(""),
                        Cell::new(""),
                        Cell::new(""),
                        Cell::new(""),
                    ]);
                }
            }
            let name = format!("{}{}", "  ".repeat(parts.len() - 1), parts[parts.len() - 1]);
            table.add_row(workspace_row(name, info));
        } else {
            table.add_row(workspace_row(info.name.clone(), info));
        }
    }
    println!("{table}");
}

fn show_template(template: &TemplateInfo) {
    println!("Template added · {}@{}", template.name, template.revision);
    let mut table = table(&["Property", "Value"]);
    table.add_row(["Revision".into(), template.revision.to_string()]);
    table.add_row(["Logical size".into(), size(template.logical_size)]);
    table.add_row([
        "Package manager",
        template.package_manager.as_deref().unwrap_or("—"),
    ]);
    if let Some(description) = &template.description {
        table.add_row(["Description", description]);
    }
    table.add_row([
        "Included only".into(),
        if template.inclusions.is_empty() {
            "All files".into()
        } else {
            template.inclusions.join(", ")
        },
    ]);
    table.add_row(["Excluded".into(), join_or_none(&template.exclusions)]);
    if template.template_config {
        table.add_row(["Template config", "devspace.yaml (template only)"]);
    }
    table.add_row(["Template ID", &template.id]);
    println!("{table}");
}

fn show_templates(templates: &[TemplateInfo]) {
    println!("Templates · {} revisions", templates.len());
    let mut table = table(&[
        "Template",
        "Rev",
        "Size",
        "Package manager",
        "File policy",
        "Description",
    ]);
    for template in templates {
        let policy = if template.inclusions.is_empty() {
            "All files".into()
        } else {
            format!("{} included", template.inclusions.len())
        };
        let policy = if template.exclusions.is_empty() {
            policy
        } else {
            format!("{policy}, {} excluded", template.exclusions.len())
        };
        table.add_row([
            Cell::new(&template.name),
            Cell::new(template.revision).set_alignment(CellAlignment::Right),
            amount(template.logical_size),
            Cell::new(template.package_manager.as_deref().unwrap_or("—")),
            Cell::new(policy),
            Cell::new(template.description.as_deref().unwrap_or("—")),
        ]);
    }
    println!("{table}");
}

fn run() -> Result<()> {
    CompleteEnv::with_factory(Cli::command)
        .var("DEVSPACE_COMPLETE")
        .bin("devspace")
        .completer("devspace")
        .complete();
    let cli = Cli::parse();
    if let Command::Completions { shell } = cli.command {
        return generate_completions(shell);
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
            show_workspace(
                "Workspace created",
                &engine.create(
                    &name,
                    template.as_deref(),
                    exclusions,
                    open || incognito,
                    incognito,
                    &cwd,
                )?,
            );
        }
        Command::Open { name, path } => {
            let target = match path {
                Some(path) => path,
                None => std::env::current_dir()?,
            };
            show_workspace("Workspace opened", &engine.open(&name, &target)?);
        }
        Command::Close => {
            let info = engine.close(&std::env::current_dir()?)?;
            let title = if info.incognito {
                "Temporary workspace discarded"
            } else {
                "Workspace saved and closed"
            };
            show_workspace(title, &info);
        }
        Command::Ls { tree, json } => {
            let instances = engine.list()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&instances)?);
            } else {
                show_workspaces(&instances, tree);
            }
        }
        Command::Inspect { name, json } => {
            let info = engine.inspect(&name)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                show_workspace("Workspace details", &info);
            }
        }
        Command::Rename { name, new_name } => {
            show_workspace("Workspace renamed", &engine.rename(&name, &new_name)?);
        }
        Command::Rm { name } => {
            engine.remove(&name)?;
            println!("Workspace removed · {name}");
        }
        Command::Recover => {
            let messages = engine.recover()?;
            println!("Recovery");
            let mut table = table(&["Result"]);
            for message in messages {
                table.add_row([message]);
            }
            println!("{table}");
        }
        Command::Template { command } => match command {
            TemplateCommand::Add {
                name,
                src_dir,
                exclusions,
                package_manager,
            } => {
                show_template(&engine.template_add(
                    &name,
                    &src_dir,
                    exclusions,
                    package_manager,
                )?);
            }
            TemplateCommand::Ls => show_templates(&engine.templates()?),
            TemplateCommand::Rm { name } => {
                engine.template_remove(&name)?;
                println!("Template removed · {name}");
            }
        },
        Command::Completions { .. } => unreachable!(),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
