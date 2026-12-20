use crate::{
    palette::{ACCENT, FAILURE, PRIMARY, Rgb, SUCCESS},
    workspace_tree::WorkspaceTree,
};
use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use clap::ValueEnum;
use comfy_table::{
    Attribute, Cell, CellAlignment, Color, ContentArrangement, Table, presets::NOTHING,
};
use devspace::{FileInfo, InstanceInfo, TemplateInfo, WorkspaceDetails};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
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

#[derive(Default)]
pub struct FileViewOptions {
    pub depth: Option<usize>,
    pub branch: Option<String>,
    pub hide_excluded: bool,
}

impl FileViewOptions {
    pub fn select(&mut self, files: &mut Vec<FileInfo>) -> Result<()> {
        if let Some(branch) = &mut self.branch {
            if branch == "./" {
                *branch = ".".into();
            }
            *branch = branch
                .strip_prefix("./")
                .unwrap_or(branch)
                .trim_end_matches('/')
                .to_owned();
            if branch == "." {
                self.branch = None;
            }
        }
        if let Some(branch) = &self.branch {
            ensure!(
                !branch.is_empty() && !branch.starts_with('/'),
                "branch must be a relative workspace path"
            );
            let entry = files.iter().find(|file| file.path == *branch);
            ensure!(entry.is_some(), "file tree has no branch {branch}");
            ensure!(
                !self.hide_excluded || entry.is_some_and(|file| file.state != "excluded"),
                "branch {branch} is excluded; omit --hide-excluded to inspect it"
            );
        }
        files.retain(|file| {
            (!self.hide_excluded || file.state != "excluded")
                && self.branch.as_ref().is_none_or(|branch| {
                    file.path == *branch
                        || file
                            .path
                            .strip_prefix(branch)
                            .is_some_and(|rest| rest.starts_with('/'))
                })
        });
        Ok(())
    }
}

pub fn progress<T>(message: impl Into<String>, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    if !io::stderr().is_terminal() {
        return operation();
    }
    let spinner = ProgressBar::new_spinner();
    spinner.set_draw_target(ProgressDrawTarget::stderr());
    let template = "{spinner} {msg}";
    spinner.set_style(
        ProgressStyle::with_template(template)?
            .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏", "✓"]),
    );
    let message = message.into();
    spinner.set_message(if std::env::var_os("NO_COLOR").is_none() {
        format!("\x1b[{}m{message}\x1b[0m", ACCENT.ansi(false))
    } else {
        message
    });
    spinner.enable_steady_tick(Duration::from_millis(80));
    let result = operation();
    spinner.finish_and_clear();
    result
}

pub(crate) fn styled() -> bool {
    io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub(crate) fn paint(text: &str, code: &str) -> String {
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

pub(crate) fn safe(text: &str) -> String {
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

/// Use the shell's home shorthand only when the path is inside that home.
pub(crate) fn location(path: &Path) -> String {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    if let Some(home) = home {
        let relative = path.strip_prefix(&home).ok().or_else(|| {
            std::fs::canonicalize(&home)
                .ok()
                .and_then(|home| path.strip_prefix(home).ok())
        });
        if let Some(relative) = relative {
            return if relative.as_os_str().is_empty() {
                "~".into()
            } else {
                format!("~/{}", relative.display())
            };
        }
    }
    path.display().to_string()
}

pub fn success(action: &str, subject: &str, detail: Option<&str>) {
    print!(
        "{} {}",
        paint(&format!("✓ {action}"), &SUCCESS.ansi(true)),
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

pub(crate) fn status_name(state: &str) -> (&str, Option<Rgb>) {
    match state {
        "open" => ("Open", Some(SUCCESS)),
        "closed" => ("Closed", None),
        "disposed" => ("Disposed", None),
        "opening" => ("Opening", Some(ACCENT)),
        "saving" => ("Saving", Some(ACCENT)),
        "snapshot_ready" => ("Snapshot ready", Some(ACCENT)),
        "cleanup_pending" => ("Cleanup pending", Some(ACCENT)),
        other => (other, Some(ACCENT)),
    }
}

fn status_cell(info: &InstanceInfo) -> Cell {
    let (label, color) = status_name(&info.state);
    let text = if info.incognito {
        format!("{label} · temp")
    } else {
        label.into()
    };
    let cell = Cell::new(text);
    if styled() {
        cell.fg(color.map_or(Color::DarkGrey, Rgb::table))
    } else {
        cell
    }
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
                    cell.add_attribute(Attribute::Bold).fg(PRIMARY.table())
                } else {
                    cell
                }
            })
            .collect::<Vec<_>>(),
    );
    for index in 0..headers.len() {
        if let Some(column) = table.column_mut(index) {
            column.set_padding((1, if index + 1 == headers.len() { 1 } else { 4 }));
        }
    }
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
                .map_or("-".into(), |path| safe(&location(path))),
        ),
    ]
}

pub fn workspaces(instances: &[InstanceInfo], tree: bool, scope: Option<&str>) {
    if instances.is_empty() {
        if let Some(scope) = scope {
            println!("No workspaces under {scope}.");
        } else {
            println!("No workspaces yet. Create one with devspace create <name>.");
        }
        return;
    }
    let mut list = columns(&["Workspace", "Status", "Template", "Delta", "Location"]);
    let padding = if io::stdout().is_terminal()
        && crossterm::terminal::size().is_ok_and(|(width, _)| width < 80)
    {
        4
    } else {
        6
    };
    for index in 0..4 {
        if let Some(column) = list.column_mut(index) {
            column.set_padding((1, padding));
        }
    }
    let hierarchy = WorkspaceTree::new(instances, scope);
    for row in hierarchy.rows(tree) {
        let suffix = if row.is_container { "/" } else { "" };
        let name = format!("{}{}{suffix}", "  ".repeat(row.depth), row.node.label);
        if let Some(info) = row.workspace() {
            list.add_row(workspace_row(name, info));
        } else {
            let group = Cell::new(name);
            let group = if styled() {
                group.add_attribute(Attribute::Bold)
            } else {
                group
            };
            list.add_row([
                group,
                Cell::new("-"),
                Cell::new("-"),
                Cell::new(size(row.node.descendant_delta())).set_alignment(CellAlignment::Right),
                Cell::new("-"),
            ]);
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

pub fn heading(title: &str) {
    println!("\n{}", paint(title, &PRIMARY.ansi(true)));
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
        property("Location", &location(path));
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

fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

pub(crate) struct FileTree<'a> {
    children: BTreeMap<&'a str, Vec<&'a FileInfo>>,
    descendants: BTreeMap<&'a str, usize>,
}

impl<'a> FileTree<'a> {
    pub(crate) fn new(files: &'a [FileInfo]) -> Self {
        let mut tree = Self {
            children: BTreeMap::new(),
            descendants: BTreeMap::new(),
        };
        for file in files {
            let mut parent = parent_path(&file.path);
            tree.children.entry(parent).or_default().push(file);
            while !parent.is_empty() {
                *tree.descendants.entry(parent).or_default() += 1;
                parent = parent_path(parent);
            }
        }
        for children in tree.children.values_mut() {
            children.sort_by_key(|file| {
                (
                    file.state == "excluded",
                    file.kind != "directory",
                    file.path.as_str(),
                )
            });
        }
        tree
    }

    pub(crate) fn children(&self, path: &str) -> &[&'a FileInfo] {
        self.children
            .get(path)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

struct TreeRender<'a> {
    tree: &'a FileTree<'a>,
    depth: usize,
    expand_excluded: bool,
    full: bool,
    remaining: usize,
    collapsed: bool,
    truncated: bool,
}

impl TreeRender<'_> {
    fn nodes(&mut self, nodes: &[&FileInfo], prefix: &str, level: usize) {
        for (index, file) in nodes.iter().enumerate() {
            if self.remaining == 0 {
                self.truncated = true;
                return;
            }
            self.remaining -= 1;
            let last = index + 1 == nodes.len();
            let connector = if last { "└── " } else { "├── " };
            let children = self.tree.children(&file.path);
            let collapsed = !children.is_empty()
                && ((self.depth != 0 && level >= self.depth)
                    || (file.state == "excluded" && !self.expand_excluded));
            self.collapsed |= collapsed;
            self.line(file, prefix, connector, !children.is_empty(), collapsed);
            if !collapsed && !children.is_empty() {
                let child_prefix = format!("{prefix}{}", if last { "    " } else { "│   " });
                self.nodes(children, &child_prefix, level + 1);
            }
        }
    }

    fn line(
        &self,
        file: &FileInfo,
        prefix: &str,
        connector: &str,
        has_children: bool,
        collapsed: bool,
    ) {
        let (symbol, style) = match file.state.as_str() {
            "added" => ("+", Some(SUCCESS)),
            "modified" => ("~", Some(ACCENT)),
            "deleted" => ("-", Some(FAILURE)),
            "excluded" => ("×", None),
            _ => ("·", None),
        };
        let name = file.path.rsplit('/').next().unwrap_or(&file.path);
        let directory = file.kind == "directory";
        let name = format!(
            "{}{suffix}",
            safe(name),
            suffix = if directory { "/" } else { "" }
        );
        let label = if file.state == "excluded" {
            dim(&name)
        } else if directory {
            paint(&name, &ACCENT.ansi(false))
        } else {
            name
        };
        print!(
            "  {}{} ",
            dim(&format!("{prefix}{connector}")),
            style.map_or_else(|| dim(symbol), |color| paint(symbol, &color.ansi(false)))
        );
        if has_children {
            print!("{} ", dim(if collapsed { "▸" } else { "▾" }));
        }
        print!("{label}");
        if let Some(target) = &file.target {
            print!(" → {}", safe(target));
        }
        if file.state == "excluded" {
            print!("  {}", dim("excluded"));
        }
        if collapsed {
            let count = self
                .tree
                .descendants
                .get(file.path.as_str())
                .copied()
                .unwrap_or(0);
            print!("  {}", dim(&format!("({count} entries)")));
        } else if self.full
            && let Some(bytes) = file.size
            && file.state != "deleted"
        {
            print!("  {}", dim(&size(bytes)));
        }
        println!();
    }
}

fn files(details: &WorkspaceDetails, full: bool, options: &FileViewOptions) {
    let files = &details.files;
    let current = files
        .iter()
        .filter(|entry| !matches!(entry.state.as_str(), "deleted" | "excluded"));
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
    let excluded = files
        .iter()
        .filter(|entry| entry.state == "excluded")
        .count();
    println!(
        "  {file_count} {} · {directories} {} · {links} {}",
        if file_count == 1 { "file" } else { "files" },
        if directories == 1 {
            "directory"
        } else {
            "directories"
        },
        if links == 1 { "link" } else { "links" },
    );
    print!(
        "  {} · {} · {} against baseline",
        paint(
            &format!("{added} added"),
            &if added > 0 {
                SUCCESS.ansi(false)
            } else {
                "2".into()
            }
        ),
        paint(
            &format!("{modified} modified"),
            &if modified > 0 {
                ACCENT.ansi(false)
            } else {
                "2".into()
            }
        ),
        paint(
            &format!("{deleted} deleted"),
            &if deleted > 0 {
                FAILURE.ansi(false)
            } else {
                "2".into()
            }
        )
    );
    if excluded > 0 {
        print!(" · {}", dim(&format!("{excluded} excluded")));
    }
    println!();
    if files.is_empty() {
        println!("  {}", dim("Empty file tree"));
        return;
    }
    let tree = FileTree::new(files);
    let mut render = TreeRender {
        tree: &tree,
        depth: options.depth.unwrap_or(2),
        expand_excluded: options.depth.is_some() || options.branch.is_some(),
        full,
        remaining: if full { usize::MAX } else { 8 },
        collapsed: false,
        truncated: false,
    };
    if let Some(branch) = &options.branch {
        // The input selection has already been validated and restricted to this branch.
        if let Some(root) = files.iter().find(|file| file.path == *branch) {
            render.nodes(&[root], "", 0);
        }
    } else {
        render.nodes(tree.children(""), "", 1);
    }
    if render.truncated {
        println!("  {}", dim("… more entries · --view files"));
    }
    if render.collapsed {
        println!("  {}", dim("Expand with --depth <n> or --branch <path>"));
    }
    if excluded > 0 && full {
        println!("  {}", dim("Hide excluded entries with --hide-excluded"));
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
        println!("  {}", paint(&safe(error), &FAILURE.ansi(false)));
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
        print!("  {}", paint(&safe(&service.name), &ACCENT.ansi(true)));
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
        property("Source", "config.devspace.yaml · template revision");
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
            let detail = if matches!(event.event.as_str(), "open" | "close" | "adopt")
                && Path::new(&event.detail).is_absolute()
            {
                location(Path::new(&event.detail))
            } else {
                event.detail.clone()
            };
            print!("  {}", safe(&detail));
        }
        println!();
    }
}

pub fn inspect(details: &WorkspaceDetails, view: InspectView, file_options: &FileViewOptions) {
    let (status, color) = status_name(&details.info.state);
    println!(
        "{}  {}",
        bold(&details.info.name),
        color.map_or_else(|| dim(status), |color| paint(status, &color.ansi(false)))
    );
    match view {
        InspectView::Summary => {
            overview(details, false);
            heading("Files");
            files(details, false, file_options);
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
            files(details, true, file_options);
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
