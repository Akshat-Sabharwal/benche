use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use devspace::{Engine, InstanceInfo};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(name = "devspace", about = "Manage local development workspaces")]
struct Cli {
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Create {
        name: String,
        #[arg(long)]
        template: Option<String>,
        #[arg(
            long,
            help = "Open immediately; without a template, adopt a non-empty current directory as the baseline"
        )]
        open: bool,
        #[arg(long)]
        incognito: bool,
        #[arg(
            long = "exclude",
            help = "Omit matching names or relative paths from saved workspaces (repeatable)"
        )]
        exclusions: Vec<String>,
    },
    Open {
        name: String,
        #[arg(long)]
        path: Option<PathBuf>,
    },
    Close,
    Ls {
        #[arg(long)]
        tree: bool,
        #[arg(long)]
        json: bool,
    },
    Inspect {
        name: String,
        #[arg(long)]
        json: bool,
    },
    Rename {
        name: String,
        new_name: String,
    },
    Rm {
        name: String,
        #[arg(long)]
        yes: bool,
    },
    Recover,
    Template {
        #[command(subcommand)]
        command: TemplateCommand,
    },
}

#[derive(Subcommand)]
enum TemplateCommand {
    Add {
        name: String,
        directory: PathBuf,
        #[arg(
            long = "exclude",
            help = "Omit matching names or relative paths from the template (repeatable)"
        )]
        exclusions: Vec<String>,
        #[arg(
            long,
            help = "Package manager preference for Node templates (default: pnpm)"
        )]
        package_manager: Option<String>,
    },
    Ls,
    Rm {
        name: String,
    },
}

fn show(info: &InstanceInfo) {
    println!(
        "{}  [{}]  template: {}  id: {}",
        info.name, info.state, info.template, info.id
    );
    if let Some(path) = &info.path {
        println!("  path: {}", path.display());
    }
    if info.adopted_baseline {
        println!("  baseline: adopted directory");
    }
    println!(
        "  logical: {} bytes, stored: {} bytes{}",
        info.logical_size,
        info.stored_size,
        if info.incognito { ", incognito" } else { "" }
    );
    if !info.exclusions.is_empty() {
        println!("  excluded on reopen: {}", info.exclusions.join(", "));
    }
    if let Some(manager) = &info.package_manager {
        println!("  package manager: {manager}");
    }
}

fn show_tree(instances: &[InstanceInfo]) {
    let mut shown_groups = BTreeSet::new();
    for info in instances {
        let parts: Vec<_> = info.name.split(':').collect();
        for depth in 0..parts.len().saturating_sub(1) {
            if shown_groups.insert(parts[..=depth].join(":")) {
                println!("{}{}:", "  ".repeat(depth), parts[depth]);
            }
        }
        println!(
            "{}{} [{}]",
            "  ".repeat(parts.len() - 1),
            parts[parts.len() - 1],
            info.state
        );
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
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
            show(&engine.create(
                &name,
                template.as_deref(),
                exclusions,
                open || incognito,
                incognito,
                &cwd,
            )?);
        }
        Command::Open { name, path } => {
            let target = match path {
                Some(path) => path,
                None => std::env::current_dir()?,
            };
            show(&engine.open(&name, &target)?);
        }
        Command::Close => {
            show(&engine.close(&std::env::current_dir()?)?);
        }
        Command::Ls { tree, json } => {
            let instances = engine.list()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&instances)?);
            } else if tree {
                show_tree(&instances);
            } else {
                for info in instances {
                    show(&info);
                }
            }
        }
        Command::Inspect { name, json } => {
            let info = engine.inspect(&name)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                show(&info);
            }
        }
        Command::Rename { name, new_name } => show(&engine.rename(&name, &new_name)?),
        Command::Rm { name, yes } => {
            if !yes {
                eprint!("Remove instance {name}? [y/N] ");
                io::stderr().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    bail!("Removal cancelled");
                }
            }
            engine.remove(&name)?;
            println!("Removed {name}");
        }
        Command::Recover => {
            for message in engine.recover()? {
                println!("{message}");
            }
        }
        Command::Template { command } => match command {
            TemplateCommand::Add {
                name,
                directory,
                exclusions,
                package_manager,
            } => {
                let template =
                    engine.template_add(&name, &directory, exclusions, package_manager)?;
                println!(
                    "Added {} revision {} ({})",
                    template.name, template.revision, template.id
                );
                if let Some(manager) = &template.package_manager {
                    println!("Package manager: {manager}");
                }
                if !template.exclusions.is_empty() {
                    println!("Excluded paths: {}", template.exclusions.join(", "));
                }
            }
            TemplateCommand::Ls => {
                for template in engine.templates()? {
                    println!(
                        "{} revision {}  {}  {} bytes{}",
                        template.name,
                        template.revision,
                        template.id,
                        template.logical_size,
                        template
                            .package_manager
                            .as_ref()
                            .map_or(String::new(), |manager| format!("  {manager}"))
                    );
                }
            }
            TemplateCommand::Rm { name } => {
                engine.template_remove(&name)?;
                println!("Removed template {name}");
            }
        },
    }
    Ok(())
}
