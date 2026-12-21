mod actions;
mod form;
mod view;

use self::{
    actions::{CreateRequest, JobResult, Operation, Outcome, Snapshot, SnapshotTree},
    form::{Field, Form, FormEvent},
};
use crate::{output, workspace_tree::WorkspaceTree};
use anyhow::{Context, Result, ensure};
use benche::{Engine, FileInfo, InstanceInfo, Language, ScaffoldSpec, TemplateInfo, WorkspaceLog};
use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect};
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal},
    path::PathBuf,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Workspaces,
    Templates,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DetailTab {
    Overview,
    Files,
    Log,
}
impl DetailTab {
    const ALL: [Self; 3] = [Self::Overview, Self::Files, Self::Log];
    fn name(self, has_git: bool) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Overview => "Overview",
            Self::Log if has_git => "Git log",
            Self::Log => "Spacelog",
        }
    }
    fn next(self, direction: isize) -> Self {
        let index = Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0);
        Self::ALL[(index as isize + direction).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Navigation,
    Details,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Open,
    Closed,
    Pending,
}
impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::Pending => "Pending",
        }
    }
    fn next(self) -> Self {
        match self {
            Self::All => Self::Open,
            Self::Open => Self::Closed,
            Self::Closed => Self::Pending,
            Self::Pending => Self::All,
        }
    }
    fn matches(self, info: &InstanceInfo) -> bool {
        match self {
            Self::All => true,
            Self::Open => info.state == "open",
            Self::Closed => info.state == "closed",
            Self::Pending => !matches!(info.state.as_str(), "open" | "closed"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Workspace,
    Start(Action),
    Group,
    Template,
    Builtin,
    Setting,
}
#[derive(Clone)]
struct NavRow {
    key: String,
    label: String,
    kind: RowKind,
    state: String,
    bytes: u64,
    marked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Create,
    Scaffold,
    Open,
    Switch,
    Close,
    Rename,
    Remove,
    Import,
    Capture,
    RemoveTemplate,
    Setup,
    Target,
    Storage,
    Recover,
    Refresh,
    Help,
}

impl Action {
    const ALL: [Self; 16] = [
        Self::Create,
        Self::Scaffold,
        Self::Open,
        Self::Switch,
        Self::Close,
        Self::Rename,
        Self::Remove,
        Self::Import,
        Self::Capture,
        Self::RemoveTemplate,
        Self::Setup,
        Self::Target,
        Self::Storage,
        Self::Recover,
        Self::Refresh,
        Self::Help,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Create => "Create workspace",
            Self::Scaffold => "Scaffold project",
            Self::Open => "Open selected",
            Self::Switch => "Switch to selected",
            Self::Close => "Save and close selected",
            Self::Rename => "Rename selected",
            Self::Remove => "Remove selected workspaces",
            Self::Import => "Import template",
            Self::Capture => "Capture open workspace as template",
            Self::RemoveTemplate => "Remove selected templates",
            Self::Setup => "Prepare development environment",
            Self::Target => "Change working directory",
            Self::Storage => "Move global storage",
            Self::Recover => "Recover interrupted operations",
            Self::Refresh => "Refresh",
            Self::Help => "Keyboard shortcuts",
        }
    }
    fn shortcut(self) -> &'static str {
        match self {
            Self::Create => "n",
            Self::Scaffold => "g",
            Self::Open => "o",
            Self::Switch => "s",
            Self::Close => "c",
            Self::Rename => "r",
            Self::Remove => "d",
            Self::Import => "a",
            Self::Capture => "t",
            Self::RemoveTemplate => "d",
            Self::Setup => "u",
            Self::Target => "p",
            Self::Storage => "m",
            Self::Recover => "R",
            Self::Refresh => "F5",
            Self::Help => "?",
        }
    }
    fn section(self) -> usize {
        match self {
            Self::Create
            | Self::Scaffold
            | Self::Open
            | Self::Switch
            | Self::Close
            | Self::Remove
            | Self::Rename => 0,
            Self::Import | Self::Capture | Self::RemoveTemplate => 1,
            _ => 2,
        }
    }

    fn matches_page(self, page: Page) -> bool {
        match self {
            Self::Open | Self::Switch | Self::Close | Self::Rename | Self::Remove => {
                page == Page::Workspaces
            }
            Self::RemoveTemplate => page == Page::Templates,
            _ => true,
        }
    }
}

enum FormKind {
    Create,
    CreatePaths(CreateRequest),
    Scaffold,
    Open(Vec<String>),
    Switch(String),
    Rename(Vec<String>),
    Import,
    ImportPaths {
        names: Vec<String>,
        exclusions: Vec<String>,
        manager: Option<String>,
    },
    Capture,
    Setup(String),
    Target,
    Storage,
}

enum Dialog {
    Form {
        kind: FormKind,
        form: Form,
    },
    Palette {
        section: usize,
        query: String,
        selected: usize,
    },
    Confirm {
        prompt: String,
        operation: Operation,
    },
    Help(u16),
}

struct App {
    engine: Option<Engine>,
    override_path: Option<PathBuf>,
    snapshot: Snapshot,
    target: PathBuf,
    page: Page,
    tab: DetailTab,
    focus: Focus,
    nav_selected: usize,
    nav_scroll: usize,
    file_selected: usize,
    file_scroll: usize,
    detail_scroll: u16,
    scope: Option<String>,
    template_scope: Option<String>,
    builtins: bool,
    expanded_files: BTreeSet<String>,
    marked: BTreeSet<String>,
    marked_templates: BTreeSet<String>,
    filter: Filter,
    flat: bool,
    search: String,
    searching: bool,
    hide_excluded: bool,
    selected_at: Instant,
    snapshot_files: Option<Result<SnapshotTree>>,
    workspace_log: Option<Result<WorkspaceLog>>,
    dialog: Option<Dialog>,
    worker: Option<(JoinHandle<JobResult>, &'static str)>,
    status: String,
    failure: bool,
    tick: usize,
    geometry: view::Geometry,
    quit: bool,
}

impl App {
    fn new(override_path: Option<PathBuf>) -> Result<Self> {
        let engine = Engine::new(override_path.clone())?;
        let snapshot = Snapshot::load(&engine, override_path.as_ref())?;
        let target = std::env::current_dir()?.canonicalize()?;
        let active = snapshot
            .workspaces
            .iter()
            .find(|info| info.path.as_ref() == Some(&target))
            .map(|info| info.name.clone());
        let mut app = Self {
            engine: Some(engine),
            override_path,
            snapshot,
            target,
            page: Page::Workspaces,
            tab: DetailTab::Overview,
            focus: Focus::Navigation,
            nav_selected: 0,
            nav_scroll: 0,
            file_selected: 0,
            file_scroll: 0,
            detail_scroll: 0,
            scope: None,
            template_scope: None,
            builtins: false,
            expanded_files: BTreeSet::new(),
            marked: BTreeSet::new(),
            marked_templates: BTreeSet::new(),
            filter: Filter::All,
            flat: false,
            search: String::new(),
            searching: false,
            hide_excluded: false,
            selected_at: Instant::now(),
            snapshot_files: None,
            workspace_log: None,
            dialog: None,
            worker: None,
            status: "Ready".into(),
            failure: false,
            tick: 0,
            geometry: view::Geometry::default(),
            quit: false,
        };
        if let Some(name) = active {
            app.select_workspace(&name);
        }
        Ok(app)
    }

    fn notify(&mut self, message: impl Into<String>, failure: bool) {
        self.status = message.into();
        self.failure = failure;
    }

    fn rows(&self) -> Vec<NavRow> {
        let query = self.search.to_lowercase();
        let matches = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
        match self.page {
            Page::Workspaces if self.snapshot.workspaces.is_empty() && query.is_empty() => {
                [Action::Create, Action::Scaffold, Action::Import]
                    .into_iter()
                    .map(|action| NavRow {
                        key: action.shortcut().into(),
                        label: action.label().into(),
                        kind: RowKind::Start(action),
                        state: String::new(),
                        bytes: 0,
                        marked: false,
                    })
                    .collect()
            }
            Page::Workspaces => {
                if self.flat || !query.is_empty() || self.filter != Filter::All {
                    self.snapshot
                        .workspaces
                        .iter()
                        .filter(|info| {
                            self.filter.matches(info)
                                && (matches(&info.name)
                                    || matches(&info.template)
                                    || info
                                        .path
                                        .as_ref()
                                        .is_some_and(|path| matches(&path.to_string_lossy())))
                        })
                        .map(|info| self.workspace_row(info, info.name.clone()))
                        .collect()
                } else {
                    let tree = WorkspaceTree::new(&self.snapshot.workspaces, self.scope.as_deref());
                    let mut rows: Vec<_> = tree
                        .rows(false)
                        .into_iter()
                        .map(|row| {
                            if let Some(info) = row.workspace() {
                                self.workspace_row(info, row.node.label.clone())
                            } else {
                                let group = match &self.scope {
                                    Some(scope) => format!("{scope}:{}", row.path),
                                    None => row.path,
                                };
                                NavRow {
                                    key: format!("{group}/"),
                                    label: format!("{}/", row.node.label),
                                    kind: RowKind::Group,
                                    state: String::new(),
                                    bytes: row.node.descendant_delta(),
                                    marked: self
                                        .group_names(&group)
                                        .iter()
                                        .all(|name| self.marked.contains(name)),
                                }
                            }
                        })
                        .collect();
                    rows.sort_by_key(|row| row.kind != RowKind::Group);
                    rows
                }
            }
            Page::Templates => {
                let mut rows = Vec::new();
                if self.builtins {
                    if matches("empty workspace") {
                        rows.push(NavRow {
                            key: "empty".into(),
                            label: "Empty workspace".into(),
                            kind: RowKind::Builtin,
                            state: "Built-in".into(),
                            bytes: 0,
                            marked: false,
                        });
                    }
                    for language in Language::ALL {
                        let key = format!("builtin:{}", language.name());
                        if matches(&key) || matches(language.label()) {
                            rows.push(NavRow {
                                key,
                                label: language.label().into(),
                                kind: RowKind::Builtin,
                                state: "Built-in".into(),
                                bytes: 0,
                                marked: false,
                            });
                        }
                    }
                    return rows;
                }
                let revision = |info: &TemplateInfo, label: &str| {
                    let key = format!("{}@{}", info.name, info.revision);
                    NavRow {
                        label: format!("{label}@{}", info.revision),
                        marked: self.marked_templates.contains(&key),
                        key,
                        kind: RowKind::Template,
                        state: "Saved".into(),
                        bytes: info.logical_size,
                    }
                };
                if !query.is_empty() {
                    return self
                        .snapshot
                        .templates
                        .iter()
                        .filter(|info| {
                            info.name != "empty"
                                && matches(&format!("{}@{}", info.name, info.revision))
                        })
                        .map(|info| revision(info, &info.name))
                        .collect();
                }
                let level = crate::template_tree::TemplateLevel::new(
                    &self.snapshot.templates,
                    self.template_scope.as_deref(),
                );
                for (label, members) in level.groups {
                    let key = self.template_scope.as_ref().map_or_else(
                        || format!("{label}/"),
                        |parent| format!("{parent}:{label}/"),
                    );
                    rows.push(NavRow {
                        key,
                        label: format!("{label}/"),
                        kind: RowKind::Group,
                        state: String::new(),
                        bytes: members.iter().map(|info| info.logical_size).sum(),
                        marked: members.iter().all(|info| {
                            self.marked_templates
                                .contains(&format!("{}@{}", info.name, info.revision))
                        }),
                    });
                }
                rows.extend(
                    level
                        .revisions
                        .into_iter()
                        .map(|(label, info)| revision(info, label)),
                );
                rows
            }
            Page::Settings => [
                ("target", "Working directory"),
                ("storage", "Storage location"),
                ("recover", "Recovery"),
                ("setup", "Project environment"),
            ]
            .into_iter()
            .filter(|(_, label)| matches(label))
            .map(|(key, label)| NavRow {
                key: key.into(),
                label: label.into(),
                kind: RowKind::Setting,
                state: String::new(),
                bytes: 0,
                marked: false,
            })
            .collect(),
        }
    }

    fn workspace_row(&self, info: &InstanceInfo, label: String) -> NavRow {
        NavRow {
            key: info.name.clone(),
            label,
            kind: RowKind::Workspace,
            state: info.state.clone(),
            bytes: info.stored_size,
            marked: self.marked.contains(&info.name),
        }
    }

    fn template_members(&self, group: &str) -> Vec<String> {
        let prefix = format!("{group}:");
        self.snapshot
            .templates
            .iter()
            .filter(|info| info.name.starts_with(&prefix))
            .map(|info| format!("{}@{}", info.name, info.revision))
            .collect()
    }

    fn current_scope(&self) -> Option<&str> {
        match self.page {
            Page::Templates if !self.builtins => self.template_scope.as_deref(),
            Page::Workspaces if !self.flat && self.filter == Filter::All => self.scope.as_deref(),
            _ => None,
        }
    }

    fn switch_library(&mut self) {
        self.builtins = !self.builtins;
        self.marked_templates.clear();
        self.nav_selected = 0;
        self.nav_scroll = 0;
        self.search.clear();
        self.searching = false;
        self.focus = Focus::Navigation;
        self.reset_details_position();
    }

    fn group_names(&self, group: &str) -> Vec<String> {
        self.snapshot
            .workspaces
            .iter()
            .filter(|info| {
                info.name
                    .strip_prefix(group)
                    .is_some_and(|tail| tail.starts_with(':'))
            })
            .map(|info| info.name.clone())
            .collect()
    }

    fn selected_row(&self) -> Option<NavRow> {
        self.rows().get(self.nav_selected).cloned()
    }
    fn workspace(&self, name: &str) -> Option<&InstanceInfo> {
        self.snapshot
            .workspaces
            .iter()
            .find(|info| info.name == name)
    }
    fn selected_workspace(&self) -> Option<&InstanceInfo> {
        let row = self.selected_row()?;
        (row.kind == RowKind::Workspace)
            .then(|| self.workspace(&row.key))
            .flatten()
    }
    fn selected_template(&self) -> Option<&TemplateInfo> {
        let row = self.selected_row()?;
        self.snapshot
            .templates
            .iter()
            .find(|info| format!("{}@{}", info.name, info.revision) == row.key)
    }
    fn active(&self) -> Option<&InstanceInfo> {
        self.snapshot
            .workspaces
            .iter()
            .find(|info| info.path.as_ref() == Some(&self.target))
    }

    fn selection_names(&self) -> Result<Vec<String>> {
        if self.page == Page::Workspaces && !self.marked.is_empty() {
            return Ok(self.marked.iter().cloned().collect());
        }
        let names = if self.page == Page::Workspaces {
            match self.selected_row() {
                Some(row) if row.kind == RowKind::Workspace => vec![row.key],
                Some(row) if row.kind == RowKind::Group => {
                    self.group_names(row.key.trim_end_matches('/'))
                }
                _ => vec![],
            }
        } else {
            self.active()
                .map(|info| vec![info.name.clone()])
                .unwrap_or_default()
        };
        ensure!(!names.is_empty(), "Select a workspace first");
        Ok(names)
    }

    fn select_workspace(&mut self, name: &str) {
        self.page = Page::Workspaces;
        self.browse();
        self.search.clear();
        self.filter = Filter::All;
        self.scope = parent_group(name);
        self.restore_selection(Some(name));
    }

    fn restore_selection(&mut self, key: Option<&str>) {
        let rows = self.rows();
        if let Some(key) = key
            && let Some(index) = rows.iter().position(|row| row.key == key)
        {
            self.nav_selected = index;
        } else {
            self.nav_selected = self.nav_selected.min(rows.len().saturating_sub(1));
        }
        self.reset_details_position();
    }

    fn reset_details_position(&mut self) {
        self.file_selected = 0;
        self.file_scroll = 0;
        self.detail_scroll = 0;
        if self.dialog.is_none() {
            self.status = "Ready".into();
            self.failure = false;
        }
        self.selected_at = Instant::now();
        self.snapshot_files = None;
        self.workspace_log = None;
        self.expanded_files.clear();
    }

    fn change_page(&mut self, page: Page) {
        self.browse();
        if self.page != page {
            self.page = page;
            self.nav_selected = 0;
            self.nav_scroll = 0;
            self.focus = Focus::Navigation;
            self.search.clear();
            self.searching = false;
            self.reset_details_position();
        }
    }

    fn move_grid(&mut self, down: bool) {
        let bands = &self.geometry.bands;
        let Some(row) = bands
            .iter()
            .position(|band| band.contains(&self.nav_selected))
        else {
            return;
        };
        let Some(target) = bands.get(if down { row + 1 } else { row.saturating_sub(1) }) else {
            return;
        };
        let col = self.nav_selected - bands[row].start;
        let index = (target.start + col).min(target.end - 1);
        self.move_nav(index as isize - self.nav_selected as isize);
    }

    fn browse(&mut self) {
        self.focus = Focus::Navigation;
        self.tab = DetailTab::Overview;
        self.detail_scroll = 0;
    }

    fn move_nav(&mut self, amount: isize) {
        let index = self
            .nav_selected
            .saturating_add_signed(amount)
            .min(self.rows().len().saturating_sub(1));
        if index != self.nav_selected {
            self.nav_selected = index;
            self.reset_details_position();
        }
    }

    fn enter_group(&mut self, key: &str) {
        self.browse();
        let scope = Some(key.trim_end_matches('/').to_owned());
        if self.page == Page::Templates {
            self.template_scope = scope;
        } else {
            self.scope = scope;
        }
        self.nav_selected = 0;
        self.nav_scroll = 0;
        self.reset_details_position();
    }

    fn leave_group(&mut self) {
        let scope = if self.page == Page::Templates {
            &mut self.template_scope
        } else {
            &mut self.scope
        };
        if let Some(group) = scope.take() {
            *scope = parent_group(&group);
            self.restore_selection(Some(&format!("{group}/")));
        }
    }

    fn toggle_mark(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        match row.kind {
            RowKind::Workspace => {
                if !self.marked.remove(&row.key) {
                    self.marked.insert(row.key);
                }
            }
            RowKind::Group => {
                let group = row.key.trim_end_matches('/');
                let (names, marked) = if self.page == Page::Templates {
                    (self.template_members(group), &mut self.marked_templates)
                } else {
                    (self.group_names(group), &mut self.marked)
                };
                let all = names.iter().all(|name| marked.contains(name));
                for name in names {
                    if all {
                        marked.remove(&name);
                    } else {
                        marked.insert(name);
                    }
                }
            }
            RowKind::Template
                if row.key != "empty@1" && !self.marked_templates.remove(&row.key) =>
            {
                self.marked_templates.insert(row.key);
            }
            _ => {}
        }
    }

    fn files(&self) -> Vec<(&FileInfo, String, bool)> {
        let Some(Ok(files)) = self.snapshot_files.as_ref() else {
            return vec![];
        };
        let mut rows = Vec::new();
        self.visit_files(files, "", "", &mut rows);
        rows
    }

    fn visit_files<'a>(
        &self,
        tree: &'a SnapshotTree,
        parent: &str,
        prefix: &str,
        rows: &mut Vec<(&'a FileInfo, String, bool)>,
    ) {
        let visible = |file: &&FileInfo| !self.hide_excluded || file.state != "excluded";
        let mut siblings = tree.children(parent).iter().filter(visible).peekable();
        while let Some(file) = siblings.next() {
            let last = siblings.peek().is_none();
            let branch = tree
                .children(&file.path)
                .iter()
                .any(|child| visible(&child));
            let elbow = if last { "└─ " } else { "├─ " };
            rows.push((file, format!("{prefix}{elbow}"), branch));
            if branch && self.expanded_files.contains(&file.path) {
                let guide = if last { "   " } else { "│  " };
                self.visit_files(tree, &file.path, &format!("{prefix}{guide}"), rows);
            }
        }
    }

    fn parent_file(&mut self) {
        let files = self.files();
        if let Some((file, ..)) = files.get(self.file_selected)
            && let Some((parent, _)) = file.path.rsplit_once('/')
            && let Some(index) = files.iter().position(|(entry, ..)| entry.path == parent)
        {
            self.file_selected = index;
        }
    }

    fn move_detail(&mut self, amount: isize) {
        if self.page == Page::Workspaces && self.tab == DetailTab::Files {
            self.file_selected = self
                .file_selected
                .saturating_add_signed(amount)
                .min(self.files().len().saturating_sub(1));
        } else {
            self.detail_scroll = (self.detail_scroll as usize)
                .saturating_add_signed(amount)
                .min(u16::MAX as usize) as u16;
        }
    }

    fn toggle_file(&mut self) {
        let path = self
            .files()
            .get(self.file_selected)
            .filter(|(_, _, branch)| *branch)
            .map(|(file, _, _)| file.path.clone());
        if let Some(path) = path
            && !self.expanded_files.remove(&path)
        {
            self.expanded_files.insert(path);
        }
    }

    fn change_tab(&mut self, tab: DetailTab) {
        if tab == DetailTab::Log
            && self.tab != tab
            && self.selected_workspace().is_some_and(|w| w.state == "open")
        {
            self.workspace_log = None;
        }
        self.searching = false;
        self.tab = tab;
        self.detail_scroll = 0;
        self.focus = Focus::Details;
    }

    fn form(&mut self, kind: FormKind, title: &str, fields: Vec<Field>, note: &str) {
        self.dialog = Some(Dialog::Form {
            kind,
            form: Form::new(title, fields, note),
        });
    }

    fn template_options(&self) -> Vec<String> {
        let mut options = vec!["empty".into()];
        options.extend(Language::ALL.map(|lang| format!("builtin:{}", lang.name())));
        options.extend(
            self.snapshot
                .templates
                .iter()
                .filter(|info| info.name != "empty")
                .map(|info| format!("{}@{}", info.name, info.revision)),
        );
        options
    }

    fn suggested_name(&self) -> String {
        self.selected_row()
            .filter(|row| self.page == Page::Workspaces && row.kind == RowKind::Group)
            .map(|row| row.key.trim_end_matches('/').to_owned())
            .map_or_else(String::new, |group| format!("{group}:"))
    }

    fn template_prefix(&self) -> String {
        if self.page == Page::Templates && !self.builtins && self.search.is_empty() {
            if let Some(row) = self.selected_row().filter(|row| row.kind == RowKind::Group) {
                return format!("{}:", row.key.trim_end_matches('/'));
            }
            if let Some(scope) = &self.template_scope {
                return format!("{scope}:");
            }
        }
        String::new()
    }

    fn activate(&mut self, action: Action) -> Result<Option<Operation>> {
        ensure!(
            self.worker.is_none(),
            "Wait for the current operation to finish"
        );
        match action {
            Action::Create => {
                let options = self.template_options();
                let index = self
                    .selected_row()
                    .filter(|row| matches!(row.kind, RowKind::Template | RowKind::Builtin))
                    .and_then(|row| options.iter().position(|option| option == &row.key))
                    .unwrap_or(0);
                self.form(FormKind::Create, "Create workspace", vec![
                    Field::text("Name(s)", self.suggested_name()),
                    Field::choice("Template", options, index),
                    Field::text("Directory", ""),
                    Field::text("Exclusions", ""),
                    Field::toggle("Incognito", false),
                    Field::toggle("Install tools", false),
                    Field::toggle("Open batch", false),
                ], "Blank directory uses the working directory. Multiple names create closed workspaces.");
            }
            Action::Scaffold => {
                let language = self
                    .selected_row()
                    .filter(|row| row.kind == RowKind::Builtin)
                    .and_then(|row| Language::from_name(&row.key))
                    .unwrap_or(Language::Js);
                let mut fields = vec![
                    Field::text("Name", self.suggested_name()),
                    Field::text("Directory", output::location(&self.target)),
                    choice(
                        "Language",
                        &Language::ALL.map(Language::name),
                        language.name(),
                    ),
                ];
                let spec = ScaffoldSpec::new(language);
                fields.extend(scaffold_fields(&spec, true));
                self.form(FormKind::Scaffold, "Scaffold project", fields, "Choose the tools and leave the source files empty. Enter creates the workspace.");
            }
            Action::Open => {
                let names = self.selection_names()?;
                let mut fields: Vec<_> = names
                    .iter()
                    .map(|name| {
                        Field::text(
                            name,
                            if names.len() == 1 {
                                output::location(&self.target)
                            } else {
                                String::new()
                            },
                        )
                    })
                    .collect();
                fields.push(Field::toggle("Install tools", false));
                self.form(
                    FormKind::Open(names),
                    "Open workspace",
                    fields,
                    "Use an existing empty directory for each workspace.",
                );
            }
            Action::Switch => {
                let names = self.selection_names()?;
                ensure!(names.len() == 1, "Select a single destination workspace");
                self.form(
                    FormKind::Switch(names[0].clone()),
                    "Switch workspace",
                    vec![
                        Field::text("Directory", output::location(&self.target)),
                        Field::toggle("Install tools", false),
                    ],
                    "Save the current workspace in that directory, then open the selected one.",
                );
            }
            Action::Close => {
                let names = self.selection_names()?;
                return Ok(Some(Operation::Close(names)));
            }
            Action::Rename => {
                let names = self.selection_names()?;
                let fields = names
                    .iter()
                    .map(|name| Field::text(format!("Rename {name}"), name))
                    .collect();
                self.form(
                    FormKind::Rename(names),
                    "Rename workspaces",
                    fields,
                    "Ctrl+U clears a field.",
                );
            }
            Action::Remove => {
                let names = self.selection_names()?;
                ensure!(
                    names.iter().all(|name| self
                        .workspace(name)
                        .is_some_and(|info| info.state == "closed")),
                    "Close the selected workspaces before removing them"
                );
                self.dialog = Some(Dialog::Confirm {
                    prompt: format!("Permanently remove {}?", names.join(", ")),
                    operation: Operation::Remove(names),
                });
            }
            Action::Import => {
                self.form(
                    FormKind::Import,
                    "Import templates",
                    vec![
                        Field::text("Name(s)", self.template_prefix()),
                        Field::text("Source directory", output::location(&self.target)),
                        Field::text("Exclusions", ""),
                        Field::text("Package manager", ""),
                    ],
                    "For multiple names, choose a source directory for each on the next screen.",
                );
            }
            Action::Capture => {
                let target = self
                    .selected_workspace()
                    .and_then(|info| info.path.as_ref())
                    .unwrap_or(&self.target);
                self.form(
                    FormKind::Capture,
                    "Capture template",
                    vec![
                        Field::text("Name(s)", self.template_prefix()),
                        Field::text("Open workspace", output::location(target)),
                    ],
                    "Save the current files as one or more reusable template revisions.",
                );
            }
            Action::RemoveTemplate => {
                let names = if self.marked_templates.is_empty() {
                    self.selected_row()
                        .filter(|row| row.kind == RowKind::Template && row.key != "empty@1")
                        .map(|row| vec![row.key])
                        .unwrap_or_default()
                } else {
                    self.marked_templates.iter().cloned().collect()
                };
                ensure!(!names.is_empty(), "Select an imported template revision");
                self.dialog = Some(Dialog::Confirm {
                    prompt: format!("Remove {}?", names.join(", ")),
                    operation: Operation::RemoveTemplates(names),
                });
            }
            Action::Setup => {
                let name = self
                    .selected_workspace()
                    .filter(|info| info.state == "open" && info.scaffold.is_some())
                    .or_else(|| self.active().filter(|info| info.scaffold.is_some()))
                    .context("Select an open scaffolded workspace")?
                    .name
                    .clone();
                self.form(
                    FormKind::Setup(name),
                    "Prepare environment",
                    vec![Field::toggle("Install missing tools", true)],
                    "Recreate the selected project's development environment.",
                );
            }
            Action::Target => {
                self.form(
                    FormKind::Target,
                    "Working directory",
                    vec![Field::text("Directory", output::location(&self.target))],
                    "Choose the default target for workspace operations.",
                );
            }
            Action::Storage => {
                ensure!(
                    self.override_path.is_none() && std::env::var_os("BENCHE_DATA_DIR").is_none(),
                    "Open the global store to change its location"
                );
                self.form(
                    FormKind::Storage,
                    "Move storage",
                    vec![Field::text(
                        "Directory",
                        output::location(&self.snapshot.storage),
                    )],
                    "The existing store is moved after verification.",
                );
            }
            Action::Recover => return Ok(Some(Operation::Recover)),
            Action::Refresh => return Ok(Some(Operation::Refresh)),
            Action::Help => self.dialog = Some(Dialog::Help(0)),
        }
        Ok(None)
    }

    fn submit(&mut self, kind: &FormKind, form: &Form) -> Result<Option<Operation>> {
        let text = |index: usize| form.fields[index].as_text();
        let boolean = |index: usize| form.fields[index].as_bool();
        let operation = match kind {
            FormKind::Create => {
                let names = names(text(0))?;
                let mut request = CreateRequest {
                    names,
                    template: Some(text(1).into()),
                    scaffold: None,
                    exclusions: list(text(3)),
                    incognito: boolean(4),
                    paths: vec![],
                    install_tools: boolean(5),
                };
                if request.names.len() == 1 {
                    request.paths.push(if text(2).trim().is_empty() {
                        self.target.clone()
                    } else {
                        path(text(2))?
                    });
                } else if boolean(6) || request.incognito || !text(2).trim().is_empty() {
                    let fields = request
                        .names
                        .iter()
                        .enumerate()
                        .map(|(index, name)| {
                            Field::text(name, if index == 0 { text(2) } else { "" })
                        })
                        .collect();
                    self.form(
                        FormKind::CreatePaths(request),
                        "Batch targets",
                        fields,
                        "One existing directory per workspace.",
                    );
                    return Ok(None);
                }
                Operation::Create(request)
            }
            FormKind::CreatePaths(request) => Operation::Create(CreateRequest {
                names: request.names.clone(),
                template: request.template.clone(),
                scaffold: request.scaffold.clone(),
                exclusions: request.exclusions.clone(),
                incognito: request.incognito,
                install_tools: request.install_tools,
                paths: form
                    .fields
                    .iter()
                    .map(|field| path(field.as_text()))
                    .collect::<Result<Vec<_>>>()?,
            }),
            FormKind::Scaffold => {
                let name = names(text(0))?;
                ensure!(name.len() == 1, "Provide a single scaffold name");
                let spec = scaffold_spec(form)?;
                let install = form.fields.last().is_some_and(Field::as_bool);
                Operation::Create(CreateRequest {
                    names: name,
                    template: None,
                    scaffold: Some(spec),
                    exclusions: vec![],
                    incognito: false,
                    paths: vec![if text(1).trim().is_empty() {
                        self.target.clone()
                    } else {
                        path(text(1))?
                    }],
                    install_tools: install,
                })
            }
            FormKind::Open(names) => Operation::Open {
                names: names.clone(),
                paths: form.fields[..names.len()]
                    .iter()
                    .map(|field| path(field.as_text()))
                    .collect::<Result<Vec<_>>>()?,
                install_tools: boolean(names.len()),
            },
            FormKind::Switch(name) => Operation::Switch {
                name: name.clone(),
                path: path(text(0))?,
                install_tools: boolean(1),
            },
            FormKind::Rename(names) => Operation::Rename(
                names
                    .iter()
                    .zip(&form.fields)
                    .map(|(name, field)| (name.clone(), field.as_text().trim().to_owned()))
                    .collect(),
            ),
            FormKind::Import => {
                let names = names(text(0))?;
                let manager = (!text(3).trim().is_empty()).then(|| text(3).trim().to_owned());
                let exclusions = list(text(2));
                if names.len() == 1 {
                    Operation::Import {
                        sources: vec![(names[0].clone(), path(text(1))?)],
                        exclusions,
                        manager,
                    }
                } else {
                    let fields = names
                        .iter()
                        .enumerate()
                        .map(|(index, name)| {
                            Field::text(name, if index == 0 { text(1) } else { "" })
                        })
                        .collect();
                    self.form(
                        FormKind::ImportPaths {
                            names,
                            exclusions,
                            manager,
                        },
                        "Template sources",
                        fields,
                        "One source directory for each template.",
                    );
                    return Ok(None);
                }
            }
            FormKind::ImportPaths {
                names,
                exclusions,
                manager,
            } => Operation::Import {
                sources: names
                    .iter()
                    .zip(&form.fields)
                    .map(|(name, field)| Ok((name.clone(), path(field.as_text())?)))
                    .collect::<Result<Vec<_>>>()?,
                exclusions: exclusions.clone(),
                manager: manager.clone(),
            },
            FormKind::Capture => Operation::Capture {
                names: names(text(0))?,
                path: path(text(1))?,
            },
            FormKind::Setup(name) => Operation::Setup {
                name: name.clone(),
                install_tools: boolean(0),
            },
            FormKind::Target => {
                let target = path(text(0))?.canonicalize()?;
                ensure!(target.is_dir(), "Working directory must exist");
                self.target = target;
                if let Some(name) = self.active().map(|info| info.name.clone()) {
                    self.select_workspace(&name);
                }
                self.notify("Working directory updated", false);
                return Ok(None);
            }
            FormKind::Storage => Operation::MoveStorage(path(text(0))?),
        };
        Ok(Some(operation))
    }

    fn palette_actions(&self, section: usize, query: &str) -> Vec<Action> {
        let query = query.to_lowercase();
        let selection = self.selection_names().unwrap_or_default();
        let selected = |state: &str| {
            !selection.is_empty()
                && selection
                    .iter()
                    .all(|name| self.workspace(name).is_some_and(|info| info.state == state))
        };
        Action::ALL
            .into_iter()
            .filter(|action| {
                action.matches_page(self.page)
                    && (if query.is_empty() {
                        action.section() == section
                    } else {
                        action.label().to_lowercase().contains(&query)
                    })
                    && match action {
                        Action::Close => selected("open"),
                        Action::Open | Action::Remove => selected("closed"),
                        Action::Switch => selection.len() == 1 && selected("closed"),
                        Action::Rename => !selection.is_empty(),
                        Action::RemoveTemplate => {
                            !self.marked_templates.is_empty() || self.selected_template().is_some()
                        }
                        _ => true,
                    }
            })
            .collect()
    }

    fn handle_dialog(&mut self, key: KeyEvent) -> Result<Option<Operation>> {
        let Some(dialog) = self.dialog.take() else {
            return Ok(None);
        };
        match dialog {
            Dialog::Form { kind, mut form } => {
                let previous_language = form.fields.get(2).map(|field| field.as_text().to_owned());
                let previous_runtime = form
                    .fields
                    .iter()
                    .find(|field| field.label == "Runtime")
                    .map(|field| field.as_text().to_owned());
                match form.handle_key(key) {
                    FormEvent::Cancel => self.notify("Cancelled", false),
                    FormEvent::Continue => {
                        if matches!(kind, FormKind::Scaffold) {
                            update_scaffold_form(
                                &mut form,
                                previous_language.as_deref(),
                                previous_runtime.as_deref(),
                            )?;
                        }
                        self.dialog = Some(Dialog::Form { kind, form });
                    }
                    FormEvent::Submit => match self.submit(&kind, &form) {
                        Ok(operation) => return Ok(operation),
                        Err(error) => {
                            self.dialog = Some(Dialog::Form { kind, form });
                            return Err(error);
                        }
                    },
                }
            }
            Dialog::Palette {
                mut section,
                mut query,
                mut selected,
            } => {
                match key.code {
                    KeyCode::Esc => return Ok(None),
                    KeyCode::Enter => {
                        if let Some(action) =
                            self.palette_actions(section, &query).get(selected).copied()
                        {
                            return self.activate(action);
                        }
                    }
                    KeyCode::Tab | KeyCode::Right | KeyCode::BackTab | KeyCode::Left => {
                        let forward = matches!(key.code, KeyCode::Tab | KeyCode::Right);
                        section = (section + if forward { 1 } else { 2 }) % 3;
                        query.clear();
                        selected = 0;
                    }
                    KeyCode::Up => selected = selected.saturating_sub(1),
                    KeyCode::Down => {
                        selected = (selected + 1).min(
                            self.palette_actions(section, &query)
                                .len()
                                .saturating_sub(1),
                        )
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        selected = 0;
                    }
                    KeyCode::Char(ch)
                        if !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        query.push(ch);
                        selected = 0;
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::Palette {
                    section,
                    query,
                    selected,
                });
            }
            Dialog::Confirm { prompt, operation } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => return Ok(Some(operation)),
                KeyCode::Esc | KeyCode::Char('n') => self.notify("Cancelled", false),
                _ => self.dialog = Some(Dialog::Confirm { prompt, operation }),
            },
            Dialog::Help(mut scroll) => {
                let page = self.geometry.modal.height.saturating_sub(4).max(1);
                match key.code {
                    KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter | KeyCode::Char('q') => {
                        return Ok(None);
                    }
                    KeyCode::Up | KeyCode::Char('k') => scroll = scroll.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => scroll = scroll.saturating_add(1),
                    KeyCode::PageUp => scroll = scroll.saturating_sub(page),
                    KeyCode::PageDown => scroll = scroll.saturating_add(page),
                    KeyCode::Home => scroll = 0,
                    KeyCode::End => scroll = self.geometry.help_limit,
                    _ => {}
                }
                self.dialog = Some(Dialog::Help(scroll.min(self.geometry.help_limit)));
            }
        }
        Ok(None)
    }

    fn handle_key(&mut self, key: KeyEvent) -> Result<Option<Operation>> {
        if key.kind == KeyEventKind::Release {
            return Ok(None);
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.dialog.is_some() {
                self.dialog = None;
            } else if self.worker.is_none() {
                self.quit = true;
            }
            return Ok(None);
        }
        if self.dialog.is_some() {
            return self.handle_dialog(key);
        }
        if self.searching {
            match key.code {
                KeyCode::Esc => {
                    self.search.clear();
                    self.searching = false;
                }
                KeyCode::Enter => self.searching = false,
                KeyCode::Backspace => {
                    self.search.pop();
                }
                KeyCode::Char(ch)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.search.push(ch)
                }
                _ => {}
            }
            self.nav_selected = 0;
            self.reset_details_position();
            return Ok(None);
        }
        if key.code == KeyCode::Char('p') && key.modifiers.contains(KeyModifiers::CONTROL) {
            ensure!(
                self.worker.is_none(),
                "Wait for the current operation to finish"
            );
            self.dialog = Some(Dialog::Palette {
                section: match self.page {
                    Page::Workspaces => 0,
                    Page::Templates => 1,
                    Page::Settings => 2,
                },
                query: String::new(),
                selected: 0,
            });
            return Ok(None);
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return Ok(None);
        }
        match key.code {
            KeyCode::Char('q') => {
                if self.worker.is_none() {
                    self.quit = true;
                }
            }
            KeyCode::Char('1') => self.change_page(Page::Workspaces),
            KeyCode::Char('2') => self.change_page(Page::Templates),
            KeyCode::Char('3') => self.change_page(Page::Settings),
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Char('z') => {
                if self.focus == Focus::Details {
                    self.browse();
                } else if self.selected_row().is_some() {
                    self.focus = Focus::Details;
                }
            }
            KeyCode::Char('/') => {
                self.searching = true;
                self.browse();
            }
            KeyCode::Esc if self.focus == Focus::Details => self.browse(),
            KeyCode::Esc => {
                self.search.clear();
                self.marked.clear();
                self.marked_templates.clear();
                self.focus = Focus::Navigation;
                self.restore_selection(None);
            }
            KeyCode::Char('f')
                if self.page == Page::Workspaces && !self.snapshot.workspaces.is_empty() =>
            {
                self.browse();
                self.filter = self.filter.next();
                self.restore_selection(None);
            }
            KeyCode::Char('v') if self.page == Page::Workspaces => {
                let key = self.selected_row().map(|row| row.key);
                self.browse();
                self.flat = !self.flat;
                self.restore_selection(key.as_deref());
            }
            KeyCode::Char(' ')
                if self.focus == Focus::Navigation
                    || self
                        .selected_row()
                        .is_some_and(|row| row.kind == RowKind::Group) =>
            {
                self.toggle_mark()
            }
            KeyCode::Up | KeyCode::Down if self.focus == Focus::Navigation => {
                self.move_grid(key.code == KeyCode::Down);
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::PageUp | KeyCode::PageDown => {
                let amount = if self.focus == Focus::Navigation {
                    self.geometry.tiles.len().max(1)
                } else {
                    self.geometry.content.height.max(1) as usize
                } as isize;
                self.move_selection(if key.code == KeyCode::PageUp {
                    -amount
                } else {
                    amount
                });
            }
            KeyCode::Home => self.move_selection(-100_000),
            KeyCode::End => self.move_selection(100_000),
            KeyCode::Left | KeyCode::Right
                if self.focus == Focus::Details && self.selected_workspace().is_some() =>
            {
                self.change_tab(
                    self.tab
                        .next(if key.code == KeyCode::Left { -1 } else { 1 }),
                );
            }
            KeyCode::Left if self.focus == Focus::Navigation => self.move_nav(-1),
            KeyCode::Right if self.focus == Focus::Navigation => self.move_nav(1),
            KeyCode::Backspace if self.tab == DetailTab::Files && self.focus == Focus::Details => {
                self.parent_file()
            }
            KeyCode::Char('b') if self.page == Page::Templates => self.switch_library(),
            KeyCode::Backspace
                if self.current_scope().is_some()
                    && self.search.is_empty()
                    && self.focus == Focus::Navigation =>
            {
                self.leave_group()
            }
            KeyCode::Enter
                if self.focus == Focus::Details
                    && self.tab == DetailTab::Files
                    && self.page == Page::Workspaces =>
            {
                self.toggle_file()
            }
            KeyCode::Enter
                if self.focus == Focus::Navigation
                    || self.selected_row().is_some_and(|row| {
                        matches!(
                            row.kind,
                            RowKind::Setting | RowKind::Start(_) | RowKind::Group
                        )
                    }) =>
            {
                if let Some(row) = self.selected_row() {
                    match row.kind {
                        RowKind::Start(action) => return self.activate(action),
                        RowKind::Group => self.enter_group(&row.key),
                        RowKind::Setting => {
                            return self.activate(match row.key.as_str() {
                                "target" => Action::Target,
                                "storage" => Action::Storage,
                                "recover" => Action::Recover,
                                _ => Action::Setup,
                            });
                        }
                        _ => self.focus = Focus::Details,
                    }
                }
            }
            KeyCode::Char('[') if self.selected_workspace().is_some() => {
                self.change_tab(self.tab.next(-1))
            }
            KeyCode::Char(']') if self.selected_workspace().is_some() => {
                self.change_tab(self.tab.next(1))
            }
            KeyCode::Char('i') if self.selected_workspace().is_some() => {
                self.change_tab(DetailTab::Files)
            }
            KeyCode::Char('x') if self.page == Page::Workspaces && self.tab == DetailTab::Files => {
                self.hide_excluded = !self.hide_excluded;
                self.file_selected = 0;
                self.file_scroll = 0;
            }
            KeyCode::Char('l') if self.selected_workspace().is_some() => {
                self.change_tab(DetailTab::Log)
            }
            KeyCode::F(5) => return self.activate(Action::Refresh),
            KeyCode::Char('?') => self.dialog = Some(Dialog::Help(0)),
            KeyCode::Char(ch) => {
                if let Some(action) = Action::ALL.into_iter().find(|action| {
                    action.matches_page(self.page) && action.shortcut() == ch.to_string()
                }) {
                    return self.activate(action);
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn move_selection(&mut self, amount: isize) {
        match self.focus {
            Focus::Navigation => self.move_nav(amount),
            Focus::Details => self.move_detail(amount),
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> Result<Option<Operation>> {
        let point = (mouse.column, mouse.row);
        if let Some(Dialog::Help(scroll)) = &mut self.dialog {
            match mouse.kind {
                MouseEventKind::ScrollDown => {
                    *scroll = scroll.saturating_add(3).min(self.geometry.help_limit)
                }
                MouseEventKind::ScrollUp => *scroll = scroll.saturating_sub(3),
                MouseEventKind::Down(MouseButton::Left) if !inside(self.geometry.modal, point) => {
                    self.dialog = None
                }
                _ => {}
            }
            return Ok(None);
        }
        if let Some(Dialog::Form { form, .. }) = &mut self.dialog {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && inside(self.geometry.modal, point)
            {
                form.click(self.geometry.modal, mouse.row);
            }
            return Ok(None);
        }
        if let Some(Dialog::Palette {
            section,
            query,
            selected,
        }) = &mut self.dialog
        {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                if let Some((index, _)) = self
                    .geometry
                    .categories
                    .iter()
                    .find(|(_, rect)| inside(*rect, point))
                {
                    *section = *index;
                    *selected = 0;
                    query.clear();
                } else if let Some(&(action, _)) = self
                    .geometry
                    .commands
                    .iter()
                    .find(|(_, rect)| inside(*rect, point))
                {
                    self.dialog = None;
                    return self.activate(action);
                } else if !inside(self.geometry.modal, point) {
                    self.dialog = None;
                }
            }
            return Ok(None);
        }
        if self.dialog.is_some() {
            return Ok(None);
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(&(key, _)) = self
                    .geometry
                    .shortcuts
                    .iter()
                    .find(|(_, area)| inside(*area, point))
                {
                    if self.searching && !matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                        self.searching = false;
                    }
                    return self.handle_key(key);
                }
                for &(page, area) in &self.geometry.pages {
                    if inside(area, point) {
                        self.change_page(page);
                        return Ok(None);
                    }
                }
                if inside(self.geometry.back, point) {
                    self.leave_group();
                    self.focus = Focus::Navigation;
                } else if let Some(&(index, _)) = self
                    .geometry
                    .tiles
                    .iter()
                    .find(|(_, rect)| inside(*rect, point))
                {
                    let already_selected = self.nav_selected == index;
                    if !already_selected {
                        self.nav_selected = index;
                        self.reset_details_position();
                    }
                    self.focus = Focus::Navigation;
                    self.searching = false;
                    if let Some(row) = self.selected_row() {
                        if mouse.modifiers.contains(KeyModifiers::CONTROL) {
                            self.toggle_mark();
                        } else if row.kind == RowKind::Group {
                            self.enter_group(&row.key);
                        } else if already_selected
                            || matches!(row.kind, RowKind::Setting | RowKind::Start(_))
                        {
                            return self
                                .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                        }
                    }
                } else if inside(self.geometry.file_area, point) {
                    self.focus = Focus::Details;
                    let index =
                        self.file_scroll + usize::from(mouse.row - self.geometry.file_area.y);
                    if index < self.files().len() {
                        self.file_selected = index;
                        self.toggle_file();
                    }
                } else if inside(self.geometry.content, point) {
                    self.searching = false;
                    self.focus = Focus::Details;
                } else {
                    for &(tab, area) in &self.geometry.tabs {
                        if inside(area, point) {
                            self.change_tab(tab);
                            break;
                        }
                    }
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let delta = if mouse.kind == MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                };
                if inside(self.geometry.nav, point) {
                    self.focus = Focus::Navigation;
                    self.move_grid(delta > 0);
                } else if inside(self.geometry.content, point) {
                    if self.focus == Focus::Navigation {
                        self.move_grid(delta > 0);
                    } else {
                        self.move_detail(delta * 3);
                    }
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn dispatch(&mut self, op: Operation, terminal: &mut TerminalSession) -> Result<()> {
        ensure!(self.worker.is_none(), "Operation already running");
        let label = op.label();
        let needs_terminal = op.needs_terminal(&self.snapshot);
        if needs_terminal {
            terminal.suspend()?;
        }
        let engine = self.engine.take();
        let data_dir = self.override_path.clone();
        if needs_terminal {
            println!("\n{label}…\n");
            let result = actions::run(engine, data_dir, op);
            terminal.resume()?;
            self.apply_result(result);
        } else {
            self.worker = Some((
                thread::spawn(move || actions::run(engine, data_dir, op)),
                label,
            ));
        }
        Ok(())
    }

    fn poll_worker(&mut self) {
        if self
            .worker
            .as_ref()
            .is_some_and(|(worker, _)| worker.is_finished())
        {
            let (worker, _) = self.worker.take().unwrap();
            match worker.join() {
                Ok(result) => self.apply_result(result),
                Err(_) => {
                    self.notify("Operation interrupted. Refresh or recover the store.", true);
                }
            }
        }
    }

    fn apply_result(&mut self, result: JobResult) {
        self.engine = result.engine;
        let key = self.selected_row().map(|row| row.key);
        let mut refresh_failed = false;
        if let Some(snapshot) = result.snapshot {
            match snapshot {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.marked.retain(|name| {
                        self.snapshot
                            .workspaces
                            .iter()
                            .any(|info| &info.name == name)
                    });
                    self.marked_templates.retain(|key| {
                        self.snapshot
                            .templates
                            .iter()
                            .any(|info| format!("{}@{}", info.name, info.revision) == *key)
                    });
                    while self
                        .scope
                        .as_ref()
                        .is_some_and(|scope| self.group_names(scope).is_empty())
                    {
                        self.scope = self.scope.as_deref().and_then(parent_group);
                    }
                    while self
                        .template_scope
                        .as_ref()
                        .is_some_and(|scope| self.template_members(scope).is_empty())
                    {
                        self.template_scope = self.template_scope.as_deref().and_then(parent_group);
                    }
                    self.restore_selection(key.as_deref());
                }
                Err(error) => {
                    refresh_failed = true;
                    self.notify(format!("Refresh failed: {error:#}"), true);
                }
            }
        }
        match result.outcome {
            Ok(Outcome::Message { text, workspace }) => {
                if let Some(name) = workspace {
                    self.select_workspace(&name);
                    self.marked.clear();
                }
                if !refresh_failed {
                    self.notify(text, false);
                }
            }
            Ok(Outcome::Files(name, files)) => {
                if self
                    .selected_workspace()
                    .is_some_and(|info| info.name == name)
                {
                    if let Ok(entries) = &files {
                        self.expanded_files = entries
                            .children("")
                            .iter()
                            .filter(|file| {
                                file.kind == "directory"
                                    && !file.path.starts_with('.')
                                    && file.state != "excluded"
                            })
                            .map(|file| file.path.clone())
                            .collect();
                    }
                    self.snapshot_files = Some(files);
                }
            }
            Ok(Outcome::Log(name, log)) => {
                if self
                    .selected_workspace()
                    .is_some_and(|info| info.name == name)
                {
                    self.workspace_log = Some(log);
                }
            }
            Err(error) => self.notify(format!("{error:#}"), true),
        }
    }

    fn request_details(&mut self, terminal: &mut TerminalSession) -> Result<()> {
        if self.worker.is_some()
            || self.dialog.is_some()
            || self.searching
            || self.selected_at.elapsed() < Duration::from_millis(160)
        {
            return Ok(());
        }
        if self.geometry.content.is_empty()
            || self.page != Page::Workspaces
            || self.tab == DetailTab::Overview
        {
            return Ok(());
        }
        if let Some(info) = self.selected_workspace() {
            let op = match self.tab {
                DetailTab::Files if self.snapshot_files.is_none() => {
                    Operation::Inspect(info.name.clone())
                }
                DetailTab::Log if self.workspace_log.is_none() => Operation::Log(info.name.clone()),
                _ => return Ok(()),
            };
            self.dispatch(op, terminal)?;
        }
        Ok(())
    }
}

fn parent_group(name: &str) -> Option<String> {
    name.rsplit_once(':').map(|(parent, _)| parent.to_owned())
}
fn inside(area: Rect, point: (u16, u16)) -> bool {
    point.0 >= area.x && point.0 < area.right() && point.1 >= area.y && point.1 < area.bottom()
}
fn names(input: &str) -> Result<Vec<String>> {
    let names: Vec<_> = input.split_whitespace().map(str::to_owned).collect();
    ensure!(!names.is_empty(), "Provide a name");
    Ok(names)
}
fn list(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}
fn path(input: &str) -> Result<PathBuf> {
    ensure!(!input.trim().is_empty(), "Enter a directory path");
    let path = PathBuf::from(input.trim());
    if let Ok(relative) = path.strip_prefix("~") {
        return Ok(
            PathBuf::from(std::env::var_os("HOME").context("HOME is unavailable")?).join(relative),
        );
    }
    Ok(path)
}
fn choice(label: &str, options: &[&str], value: &str) -> Field {
    Field::choice(
        label,
        options.iter().map(|item| (*item).to_owned()).collect(),
        options
            .iter()
            .position(|option| *option == value)
            .unwrap_or(0),
    )
}
fn scaffold_fields(spec: &ScaffoldSpec, install: bool) -> Vec<Field> {
    let mut fields = Vec::new();
    if spec.language == Language::Js {
        fields.push(choice("Runtime", &["node", "bun", "deno"], &spec.runtime));
        fields.push(Field::toggle("TypeScript", spec.typescript));
    }
    fields.push(choice("Framework", spec.frameworks(), &spec.framework));
    if spec.language == Language::Js {
        fields.push(choice(
            "Package manager",
            spec.managers(),
            &spec.package_manager,
        ));
    }
    if !spec.build_tools().is_empty() {
        fields.push(choice("Build tool", spec.build_tools(), &spec.build_tool));
    }
    fields.push(Field::toggle("Install missing tools", install));
    fields
}
fn scaffold_spec(form: &Form) -> Result<ScaffoldSpec> {
    let language = Language::from_name(form.fields[2].as_text()).context("Select a language")?;
    let mut spec = ScaffoldSpec::new(language);
    for field in &form.fields[3..] {
        match field.label.as_str() {
            "Runtime" => spec.set_runtime(field.as_text()),
            "TypeScript" => spec.typescript = field.as_bool(),
            "Framework" => spec.framework = field.as_text().into(),
            "Package manager" => spec.package_manager = field.as_text().into(),
            "Build tool" => spec.build_tool = field.as_text().into(),
            _ => {}
        }
    }
    spec.validate()?;
    Ok(spec)
}
fn scaffold_note(spec: &ScaffoldSpec) -> String {
    let missing = crate::toolchain::missing(spec);
    if missing.is_empty() {
        "Tools available · Enter creates the workspace".into()
    } else {
        format!(
            "Missing: {} · Enter creates the workspace",
            missing.join(", ")
        )
    }
}

fn update_scaffold_form(
    form: &mut Form,
    previous_language: Option<&str>,
    previous_runtime: Option<&str>,
) -> Result<()> {
    let language = form.fields[2].as_text();
    let runtime = form
        .fields
        .iter()
        .find(|field| field.label == "Runtime")
        .map(|field| field.as_text());
    if previous_language != Some(language) {
        let install = form.fields.last().is_some_and(Field::as_bool);
        let spec = ScaffoldSpec::new(Language::from_name(language).context("Select a language")?);
        form.fields.truncate(3);
        form.fields.extend(scaffold_fields(&spec, install));
    } else if runtime != previous_runtime {
        let mut spec = ScaffoldSpec::new(Language::Js);
        spec.set_runtime(runtime.context("Select a runtime")?);
        spec.typescript = form
            .fields
            .iter()
            .find(|field| field.label == "TypeScript")
            .is_some_and(Field::as_bool);
        let install = form.fields.last().is_some_and(Field::as_bool);
        let old = form
            .fields
            .iter()
            .find(|field| field.label == "Framework")
            .map(Field::as_text)
            .unwrap_or("vanilla");
        if spec.frameworks().contains(&old) {
            spec.framework = old.into();
        }
        form.fields.truncate(3);
        form.fields.extend(scaffold_fields(&spec, install));
    }
    form.note = scaffold_note(&scaffold_spec(form)?);
    Ok(())
}

struct TerminalSession {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
    active: bool,
}

impl TerminalSession {
    fn new() -> Result<Self> {
        let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        let mut session = Self {
            terminal,
            active: false,
        };
        session.resume()?;
        Ok(session)
    }
    fn resume(&mut self) -> Result<()> {
        enable_raw_mode()?;
        self.active = true;
        execute!(
            self.terminal.backend_mut(),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            Hide
        )?;
        self.terminal.clear()?;
        Ok(())
    }
    fn suspend(&mut self) -> Result<()> {
        if self.active {
            execute!(
                self.terminal.backend_mut(),
                DisableBracketedPaste,
                DisableMouseCapture,
                LeaveAlternateScreen,
                Show
            )?;
            disable_raw_mode()?;
            self.active = false;
        }
        Ok(())
    }
}
impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = self.suspend();
        let _ = disable_raw_mode();
    }
}

pub(crate) fn run(override_path: Option<PathBuf>) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "Benche requires an interactive terminal. Use benche --help for CLI commands."
    );
    let mut app = App::new(override_path)?;
    let mut terminal = TerminalSession::new()?;
    let mut redraw = true;
    while !app.quit {
        let was_busy = app.worker.is_some();
        app.poll_worker();
        if redraw || was_busy || app.worker.is_some() {
            terminal
                .terminal
                .draw(|frame| view::draw(frame, &mut app))?;
            app.tick = app.tick.wrapping_add(1);
        }
        app.request_details(&mut terminal)?;
        redraw = event::poll(Duration::from_millis(80))?;
        if redraw {
            let result = match event::read()? {
                Event::Key(key) => app.handle_key(key),
                Event::Mouse(mouse) => app.handle_mouse(mouse),
                Event::Paste(input) => {
                    if let Some(Dialog::Form { form, .. }) = &mut app.dialog {
                        form.paste(&input);
                    } else if app.searching {
                        app.search
                            .extend(input.chars().filter(|ch| !ch.is_control()));
                        app.nav_selected = 0;
                        app.reset_details_position();
                    }
                    Ok(None)
                }
                _ => Ok(None),
            };
            match result {
                Ok(Some(operation)) => {
                    if let Err(error) = app.dispatch(operation, &mut terminal) {
                        app.notify(format!("{error:#}"), true);
                    }
                }
                Ok(None) => {}
                Err(error) => app.notify(format!("{error:#}"), true),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn key(app: &mut App, code: KeyCode) -> Result<Option<Operation>> {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn execute(app: &mut App, op: Operation) {
        let result = actions::run(app.engine.take(), app.override_path.clone(), op);
        assert!(result.outcome.is_ok(), "{}", result.outcome.err().unwrap());
        app.apply_result(result);
    }

    fn type_text(app: &mut App, text: &str) {
        for ch in text.chars() {
            key(app, KeyCode::Char(ch)).unwrap();
        }
    }

    #[test]
    fn dashboard_create_switch_inspect_and_batch_actions() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("work");
        std::fs::create_dir(&target).unwrap();
        let mut app = App::new(Some(temp.path().join("data"))).unwrap();
        app.target = target.clone();
        key(&mut app, KeyCode::Char('n')).unwrap();
        type_text(&mut app, "team:first");
        let op = key(&mut app, KeyCode::Enter).unwrap().unwrap();
        execute(&mut app, op);
        assert_eq!(app.active().unwrap().name, "team:first");
        key(&mut app, KeyCode::Char('n')).unwrap();
        type_text(&mut app, "team:second");
        let op = key(&mut app, KeyCode::Enter).unwrap().unwrap();
        execute(&mut app, op);
        assert_eq!(app.selected_workspace().unwrap().state, "closed");
        key(&mut app, KeyCode::Char('s')).unwrap();
        let op = key(&mut app, KeyCode::Enter).unwrap().unwrap();
        execute(&mut app, op);
        assert_eq!(app.active().unwrap().name, "team:second");
        std::fs::write(target.join("note"), b"saved").unwrap();
        execute(&mut app, Operation::Inspect("team:second".into()));
        app.change_tab(DetailTab::Files);
        assert!(app.files().iter().any(|(file, _, _)| file.path == "note"));
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|frame| view::draw(frame, &mut app)).unwrap();
        assert!(app.geometry.file_area.width > 0);
        let op = key(&mut app, KeyCode::Char('c')).unwrap().unwrap();
        execute(&mut app, op);
        assert!(!target.join("note").exists());
        app.focus = Focus::Navigation;
        app.select_workspace("team:first");
        key(&mut app, KeyCode::Char(' ')).unwrap();
        app.select_workspace("team:second");
        key(&mut app, KeyCode::Char(' ')).unwrap();
        key(&mut app, KeyCode::Char('d')).unwrap();
        let op = key(&mut app, KeyCode::Char('y')).unwrap().unwrap();
        execute(&mut app, op);
        assert!(app.snapshot.workspaces.is_empty());
    }

    #[test]
    fn scaffold_form_defaults_and_runtime_changes() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(Some(temp.path().join("data"))).unwrap();
        key(&mut app, KeyCode::Char('g')).unwrap();
        type_text(&mut app, "starter");
        // Language starts at JS, so configure the runtime directly.
        for _ in 0..3 {
            key(&mut app, KeyCode::Tab).unwrap();
        }
        key(&mut app, KeyCode::Right).unwrap();
        let op = key(&mut app, KeyCode::Enter).unwrap().unwrap();
        let Operation::Create(request) = op else {
            panic!("expected scaffold request")
        };
        let spec = request.scaffold.unwrap();
        assert_eq!(spec.language, Language::Js);
        assert_eq!(spec.runtime, "bun");
        assert_eq!(spec.framework, "vanilla");
        assert_eq!(spec.package_manager, "bun");
    }
    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| view::draw(frame, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn click(app: &mut App, area: Rect) {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            modifiers: KeyModifiers::NONE,
            column: area.x + area.width / 2,
            row: area.y + area.height / 2,
        })
        .unwrap();
    }

    #[test]
    fn tiles_follow_grid_navigation_group_scope_and_resizing() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut app = App::new(Some(temp.path().join("data")))?;
        let home = screen(&mut app, 80, 24);
        assert!(home.contains("Create workspace") && home.contains("Scaffold project"));
        let import = app.geometry.tiles[2].1;
        click(&mut app, import);
        assert!(matches!(
            app.dialog,
            Some(Dialog::Form {
                kind: FormKind::Import,
                ..
            })
        ));
        key(&mut app, KeyCode::Esc)?;
        app.engine.as_ref().unwrap().create_many(
            &["alpha", "beta", "group:a", "group:sub:x", "last", "omega"].map(String::from),
            None,
            vec![],
            false,
            &[],
        )?;
        execute(&mut app, Operation::Refresh);
        key(&mut app, KeyCode::Home)?;
        let board = screen(&mut app, 80, 24);
        assert_eq!(app.geometry.columns, 3);
        assert!(board.contains("group/"));
        assert!(!board.contains("group:a"));
        key(&mut app, KeyCode::Down)?;
        assert_eq!(app.selected_row().unwrap().key, "alpha");
        screen(&mut app, 80, 24);
        key(&mut app, KeyCode::Down)?;
        assert_eq!(app.selected_row().unwrap().key, "omega");
        screen(&mut app, 80, 24);
        assert!(
            app.geometry
                .tiles
                .iter()
                .any(|(index, _)| *index == app.nav_selected)
        );
        key(&mut app, KeyCode::Up)?;
        key(&mut app, KeyCode::Up)?;
        screen(&mut app, 80, 24);
        let group = app.geometry.tiles[0].1;
        click(&mut app, group);
        assert_eq!(app.selected_row().unwrap().key, "group:sub/");
        assert_eq!(app.rows().len(), 2);
        key(&mut app, KeyCode::Right)?;
        assert_eq!(app.selected_workspace().unwrap().name, "group:a");
        key(&mut app, KeyCode::Left)?;
        key(&mut app, KeyCode::Enter)?;
        assert_eq!(app.selected_workspace().unwrap().name, "group:sub:x");
        key(&mut app, KeyCode::Backspace)?;
        assert_eq!(app.selected_row().unwrap().key, "group:sub/");
        screen(&mut app, 120, 30);
        let back = app.geometry.back;
        click(&mut app, back);
        assert_eq!(app.selected_row().unwrap().key, "group/");
        key(&mut app, KeyCode::Char(' '))?;
        assert_eq!(app.marked.len(), 2);
        for (width, height) in [(26, 7), (40, 16), (80, 24), (120, 32), (180, 48)] {
            screen(&mut app, width, height);
            assert!(
                app.geometry
                    .tiles
                    .iter()
                    .any(|(index, rect)| *index == app.nav_selected && !rect.is_empty())
            );
            for (_, rect) in &app.geometry.tiles {
                assert!(rect.right() <= width && rect.bottom() <= height);
                assert!(!rect.intersects(app.geometry.content));
            }
        }
        Ok(())
    }

    #[test]
    fn inspector_tabs_keep_file_selection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("project");
        std::fs::create_dir(&target)?;
        let mut app = App::new(Some(temp.path().join("data")))?;
        app.engine.as_ref().unwrap().create(
            "demo",
            None,
            vec!["cache".into()],
            true,
            false,
            &target,
        )?;
        std::fs::create_dir(target.join("src"))?;
        std::fs::write(target.join("src/lib.rs"), "content")?;
        std::fs::write(target.join("cache"), "ignored")?;
        execute(&mut app, Operation::Refresh);
        let overview = screen(&mut app, 80, 24);
        assert!(overview.contains("Overview") && overview.contains("Spacelog"));
        assert!(!overview.contains("History") && !overview.contains("Exclusions"));
        let tab = app.geometry.tabs[1].1;
        click(&mut app, tab);
        execute(&mut app, Operation::Inspect("demo".into()));
        let files = screen(&mut app, 80, 24);
        assert!(files.contains("│  └─   lib.rs") && files.contains("└─   cache"));
        assert!(files.contains("Grey = excluded") && !files.contains("✓") && !files.contains("×"));
        assert!(!files.contains("Changes only"));
        let first_row = Rect {
            height: 1,
            ..app.geometry.file_area
        };
        click(&mut app, first_row);
        assert!(!screen(&mut app, 80, 24).contains("lib.rs"));
        key(&mut app, KeyCode::Enter)?;
        key(&mut app, KeyCode::Char('x'))?;
        let hidden = screen(&mut app, 80, 24);
        assert!(!hidden.contains("cache") && hidden.contains("lib.rs"));
        key(&mut app, KeyCode::Down)?;
        screen(&mut app, 80, 24);
        assert!(app.geometry.tiles.is_empty() && app.file_selected == 1);
        key(&mut app, KeyCode::Right)?;
        execute(&mut app, Operation::Log("demo".into()));
        assert!(screen(&mut app, 80, 24).contains("Pending"));
        app.workspace_log = Some(Ok(WorkspaceLog::Git(vec![benche::GitCommit {
            hash: "abcd123".into(),
            date: "2026-12-21".into(),
            author: "Developer".into(),
            subject: "Save work".into(),
        }])));
        for width in [40, 80, 120] {
            let log = screen(&mut app, width, 24);
            assert!(
                log.contains("abcd123") && log.contains("Developer") && log.contains("Save work")
            );
            assert!(!log.contains("lib.rs") && !log.contains("Included"));
        }
        key(&mut app, KeyCode::Esc)?;
        key(&mut app, KeyCode::Char('i'))?;
        assert!(screen(&mut app, 80, 24).contains("lib.rs"));
        assert_eq!(app.file_selected, 1);
        Ok(())
    }
    #[test]
    fn saved_templates_and_starters_have_independent_navigation() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut app = App::new(Some(temp.path().join("data")))?;
        let src = temp.path().join("source");
        std::fs::create_dir(&src)?;
        for name in ["team:web:app", "team:web:app", "team:docs"] {
            app.engine
                .as_ref()
                .unwrap()
                .template_add(name, &src, vec![], None)?;
        }
        execute(&mut app, Operation::Refresh);
        key(&mut app, KeyCode::Char('2'))?;
        assert_eq!(app.rows().len(), 1);
        assert_eq!(app.selected_row().unwrap().label, "team/");
        key(&mut app, KeyCode::Enter)?;
        assert_eq!(app.selected_row().unwrap().key, "team:web/");
        key(&mut app, KeyCode::Char(' '))?;
        assert_eq!(app.marked_templates.len(), 2);
        assert!(app.marked.is_empty());
        key(&mut app, KeyCode::Enter)?;
        assert_eq!(app.selected_row().unwrap().key, "team:web:app@1");
        key(&mut app, KeyCode::Char('b'))?;
        assert!(app.rows().iter().all(|row| row.kind == RowKind::Builtin));
        key(&mut app, KeyCode::Char('b'))?;
        assert_eq!(app.selected_row().unwrap().key, "team:web:app@1");
        key(&mut app, KeyCode::Char('n'))?;
        let Some(Dialog::Form { form, .. }) = app.dialog else {
            panic!("expected create form")
        };
        assert_eq!(form.fields[1].as_text(), "team:web:app@1");
        Ok(())
    }

    #[test]
    fn action_picker_groups_commands_and_searches_across_groups() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut app = App::new(Some(temp.path().join("data")))?;
        app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL))?;
        let initial = screen(&mut app, 80, 24);
        assert!(initial.contains("Create workspace") && !initial.contains("Move global storage"));
        key(&mut app, KeyCode::Right)?;
        assert!(screen(&mut app, 80, 24).contains("Import template"));
        type_text(&mut app, "storage");
        assert!(screen(&mut app, 80, 24).contains("Move global storage"));
        key(&mut app, KeyCode::Esc)?;
        app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL))?;
        screen(&mut app, 80, 24);
        let templates = app.geometry.categories[1].1;
        click(&mut app, templates);
        screen(&mut app, 80, 24);
        let import = app.geometry.commands[0].1;
        click(&mut app, import);
        assert!(matches!(
            app.dialog,
            Some(Dialog::Form {
                kind: FormKind::Import,
                ..
            })
        ));
        Ok(())
    }
}
