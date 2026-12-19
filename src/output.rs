use anyhow::Result;
use chrono::{DateTime, Utc};
use clap::ValueEnum;
use comfy_table::{
    Attribute, Cell, CellAlignment, Color, ContentArrangement, Table, presets::NOTHING,
};
use devspace::{FileInfo, InstanceInfo, TemplateInfo, WorkspaceDetails};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal},
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum InspectView {
    #[default]
    Summary,
    Overview,
    Files,
    Services,
    Config,
    History,
}

pub fn progress<T>(message: impl Into<String>, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    if !io::stderr().is_terminal() {
        return operation();
    }
    let spinner = ProgressBar::new_spinner();
    spinner.set_draw_target(ProgressDrawTarget::stderr());
    let template = if std::env::var_os("NO_COLOR").is_some() {
        "{spinner} {msg}"
    } else {
        "{spinner:.cyan} {msg}"
    };
    spinner.set_style(
        ProgressStyle::with_template(template)?
            .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏", "✓"]),
    );
    spinner.set_message(message.into());
    spinner.enable_steady_tick(Duration::from_millis(80));
    let result = operation();
    spinner.finish_and_clear();
    result
}

fn styled() -> bool {
    io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn paint(text: &str, code: &str) -> String {
    if styled() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

fn bold(text: &str) -> String {
    paint(text, "1")
}
fn dim(text: &str) -> String {
    paint(text, "2")
}

fn safe(text: &str) -> String {
    let mut output = String::new();
    for ch in text.chars() {
        if ch.is_control() {
            output.extend(ch.escape_default());
        } else {
            output.push(ch);
        }
    }
    output
}

pub fn success(action: &str, subject: &str, detail: Option<&str>) {
    print!(
        "{} {}",
        paint(&format!("✓ {action}"), "1;32"),
        bold(&safe(subject))
    );
    if let Some(detail) = detail {
        print!("  {}", dim(&safe(detail)));
    }
    println!();
}

pub fn size(bytes: u64) -> String {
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

fn status_name(state: &str) -> (&str, Color, &str) {
    match state {
        "open" => ("Open", Color::Green, "32"),
        "closed" => ("Closed", Color::DarkGrey, "2"),
        "disposed" => ("Disposed", Color::DarkGrey, "2"),
        "opening" => ("Opening", Color::Yellow, "33"),
        "saving" => ("Saving", Color::Yellow, "33"),
        "snapshot_ready" => ("Snapshot ready", Color::Yellow, "33"),
        "cleanup_pending" => ("Cleanup pending", Color::Yellow, "33"),
        other => (other, Color::Yellow, "33"),
    }
}

fn status_cell(info: &InstanceInfo) -> Cell {
    let (label, color, _) = status_name(&info.state);
    let text = if info.incognito {
        format!("{label} · temp")
    } else {
        label.into()
    };
    let cell = Cell::new(text);
    if styled() { cell.fg(color) } else { cell }
}

fn columns(headers: &[&str]) -> Table {
    let mut table = Table::new();
    table
        .load_preset(NOTHING)
        .set_content_arrangement(ContentArrangement::Dynamic);
    table.set_header(
        headers
            .iter()
            .map(|label| {
                let cell = Cell::new(label);
                if styled() {
                    cell.add_attribute(Attribute::Bold).fg(Color::DarkGrey)
                } else {
                    cell
                }
            })
            .collect::<Vec<_>>(),
    );
    table
}

fn workspace_row(name: String, info: &InstanceInfo) -> Vec<Cell> {
    vec![
        Cell::new(name),
        status_cell(info),
        Cell::new(if info.adopted_baseline {
            "-"
        } else {
            &info.template
        }),
        Cell::new(size(info.stored_size)).set_alignment(CellAlignment::Right),
        Cell::new(
            info.path
                .as_ref()
                .map_or("-".into(), |path| safe(&path.display().to_string())),
        ),
    ]
}

pub fn workspaces(instances: &[InstanceInfo], tree: bool) {
    if instances.is_empty() {
        println!("No workspaces yet. Create one with devspace create <name>.");
        return;
    }
    let mut list = columns(&["Workspace", "Status", "Template", "Delta", "Location"]);
    let mut shown_groups = BTreeSet::new();
    for info in instances {
        if tree {
            let parts: Vec<_> = info.name.split(':').collect();
            for depth in 0..parts.len().saturating_sub(1) {
                if shown_groups.insert(parts[..=depth].join(":")) {
                    let group = Cell::new(format!("{}{} /", "  ".repeat(depth), parts[depth]));
                    let group = if styled() {
                        group.add_attribute(Attribute::Bold).fg(Color::Cyan)
                    } else {
                        group
                    };
                    list.add_row([
                        group,
                        Cell::new(""),
                        Cell::new(""),
                        Cell::new(""),
                        Cell::new(""),
                    ]);
                }
            }
            list.add_row(workspace_row(
                format!("{}{}", "  ".repeat(parts.len() - 1), parts[parts.len() - 1]),
                info,
            ));
        } else {
            list.add_row(workspace_row(info.name.clone(), info));
        }
    }
    println!("{list}");
}

pub fn templates(templates: &[TemplateInfo]) {
    let mut list = columns(&["Template", "Revision", "Size", "File policy", "Description"]);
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
        list.add_row([
            Cell::new(&template.name),
            Cell::new(template.revision).set_alignment(CellAlignment::Right),
            Cell::new(size(template.logical_size)).set_alignment(CellAlignment::Right),
            Cell::new(policy),
            Cell::new(template.description.as_deref().map_or("-".into(), safe)),
        ]);
    }
    println!("{list}");
}

fn heading(title: &str) {
    println!("\n{}", bold(title));
}

fn property(label: &str, value: &str) {
    println!("  {}  {}", dim(label), safe(value));
}

fn overview(details: &WorkspaceDetails, full: bool) {
    let info = &details.info;
    let baseline = if info.adopted_baseline {
        "Adopted baseline".into()
    } else {
        info.template.clone()
    };
    property("Template", &baseline);
    if let Some(path) = &info.path {
        property("Location", &path.display().to_string());
    }
    property(
        "Storage",
        &format!(
            "{} logical  ·  {} delta",
            size(info.logical_size),
            size(info.stored_size)
        ),
    );
    if info.incognito {
        property("Mode", "Incognito");
    }
    if let Some(description) = &details.description {
        property("Description", description);
    }
    if full {
        property("Instance ID", &info.id);
    }
}

fn file_line(file: &FileInfo, full: bool) {
    let (symbol, style) = match file.state.as_str() {
        "added" => ("+", "32"),
        "modified" => ("~", "33"),
        "deleted" => ("-", "31"),
        _ => ("·", "2"),
    };
    let suffix = if file.kind == "directory" { "/" } else { "" };
    print!("  {} {}{suffix}", paint(symbol, style), safe(&file.path));
    if let Some(target) = &file.target {
        print!(" → {}", safe(target));
    }
    if full
        && let Some(bytes) = file.size
        && file.state != "deleted"
    {
        print!("  {}", dim(&size(bytes)));
    }
    println!();
}

fn files(details: &WorkspaceDetails, full: bool) {
    let files = &details.files;
    let current = files.iter().filter(|entry| entry.state != "deleted");
    let file_count = current.clone().filter(|entry| entry.kind == "file").count();
    let directories = current
        .clone()
        .filter(|entry| entry.kind == "directory")
        .count();
    let links = current.filter(|entry| entry.kind == "symlink").count();
    let added = files.iter().filter(|entry| entry.state == "added").count();
    let modified = files
        .iter()
        .filter(|entry| entry.state == "modified")
        .count();
    let deleted = files
        .iter()
        .filter(|entry| entry.state == "deleted")
        .count();
    println!(
        "  {} files · {} directories · {} links",
        file_count, directories, links
    );
    println!(
        "  {} added · {} modified · {} deleted against baseline",
        added, modified, deleted
    );
    if full {
        if files.is_empty() {
            println!("  {}", dim("Empty workspace"));
        }
        for file in files {
            file_line(file, true);
        }
    } else {
        let changed = files.iter().filter(|entry| entry.state != "inherited");
        let preview: Vec<_> = if added + modified + deleted > 0 {
            changed.take(5).collect()
        } else {
            files.iter().take(4).collect()
        };
        for file in &preview {
            file_line(file, false);
        }
        let count = if added + modified + deleted > 0 {
            added + modified + deleted
        } else {
            files.len()
        };
        if count > preview.len() {
            println!(
                "  {}",
                dim(&format!("… {} more · --view files", count - preview.len()))
            );
        }
    }
}

fn services(details: &WorkspaceDetails, full: bool) {
    let infra = &details.infrastructure;
    let Some(compose_file) = &infra.compose_file else {
        println!("  {}", dim("No services declared"));
        return;
    };
    println!(
        "  {}",
        dim(&format!("{} · declared configuration", safe(compose_file)))
    );
    if let Some(error) = &infra.error {
        println!("  {}", paint(&safe(error), "33"));
        return;
    }
    if infra.services.is_empty() {
        println!("  {}", dim("No services declared"));
    }
    for service in infra
        .services
        .iter()
        .take(if full { usize::MAX } else { 4 })
    {
        let definition = service
            .image
            .as_ref()
            .map(|image| safe(image))
            .or_else(|| {
                service
                    .build
                    .as_ref()
                    .map(|build| format!("build {}", safe(build)))
            })
            .unwrap_or_default();
        print!("  {}", bold(&safe(&service.name)));
        if !definition.is_empty() {
            print!("  {definition}");
        }
        if !service.ports.is_empty() {
            print!("  {}", dim(&safe(&service.ports.join(", "))));
        }
        println!();
        if full {
            if let Some(build) = &service.build
                && service.image.is_some()
            {
                println!("    Build  {}", safe(build));
            }
            for (label, values) in [
                ("Depends on", &service.depends_on),
                ("Volumes", &service.volumes),
                ("Networks", &service.networks),
            ] {
                if !values.is_empty() {
                    println!("    {}  {}", dim(label), safe(&values.join(", ")));
                }
            }
        }
    }
    if !full && infra.services.len() > 4 {
        println!(
            "  {}",
            dim(&format!(
                "… {} more · --view services",
                infra.services.len() - 4
            ))
        );
    }
    if full {
        if !infra.volumes.is_empty() {
            property("Declared volumes", &infra.volumes.join(", "));
        }
        if !infra.networks.is_empty() {
            property("Declared networks", &infra.networks.join(", "));
        }
    }
}

fn compact_paths(paths: &[String], full: bool, default: &str) -> String {
    if paths.is_empty() {
        return default.into();
    }
    if full || paths.len() <= 3 {
        return paths.join(", ");
    }
    format!("{}, … {} more", paths[..3].join(", "), paths.len() - 3)
}

fn config(details: &WorkspaceDetails, full: bool) {
    let info = &details.info;
    property(
        "Package manager",
        info.package_manager.as_deref().unwrap_or("-"),
    );
    property(
        "Inclusions",
        &compact_paths(&info.inclusions, full, "All files"),
    );
    property("Exclusions", &compact_paths(&info.exclusions, full, "-"));
    if info.template_config_excluded && full {
        property("Source", "devspace.yaml · template revision");
    }
}

fn history(details: &WorkspaceDetails, full: bool) {
    if details.history.is_empty() {
        println!("  {}", dim("No history recorded"));
        return;
    }
    let start = if full {
        0
    } else {
        details.history.len().saturating_sub(3)
    };
    for event in &details.history[start..] {
        let time = DateTime::<Utc>::from_timestamp(event.timestamp as i64, 0)
            .map_or(event.timestamp.to_string(), |time| {
                time.format("%Y-%m-%d %H:%M UTC").to_string()
            });
        print!("  {}  {}", dim(&time), bold(&safe(&event.event)));
        if full && !event.detail.is_empty() {
            print!("  {}", safe(&event.detail));
        }
        println!();
    }
}

pub fn inspect(details: &WorkspaceDetails, view: InspectView) {
    let (_, _, color) = status_name(&details.info.state);
    println!(
        "{}  {}",
        bold(&details.info.name),
        paint(status_name(&details.info.state).0, color)
    );
    match view {
        InspectView::Summary => {
            overview(details, false);
            heading("Files");
            files(details, false);
            heading("Services");
            services(details, false);
            heading("Config");
            config(details, false);
            heading("History");
            history(details, false);
            println!(
                "\n{}",
                dim("Details: --view overview | files | services | config | history")
            );
        }
        InspectView::Overview => {
            heading("Overview");
            overview(details, true);
        }
        InspectView::Files => {
            heading("Files");
            files(details, true);
        }
        InspectView::Services => {
            heading("Services");
            services(details, true);
        }
        InspectView::Config => {
            heading("Config");
            config(details, true);
        }
        InspectView::History => {
            heading("History");
            history(details, true);
        }
    }
}
