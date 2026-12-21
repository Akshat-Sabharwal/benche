use super::{App, DetailTab, Dialog, Focus, NavRow, Page, RowKind};
use crate::{
    output,
    palette::{ACCENT, FAILURE, PRIMARY, Rgb, SUCCESS},
};
use benche::{FileInfo, InstanceInfo};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
};

pub(super) struct Geometry {
    pub pages: [(Page, Rect); 3],
    pub tabs: [(DetailTab, Rect); 4],
    pub nav: Rect,
    pub file_area: Rect,
    pub modal: Rect,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            pages: [
                (Page::Workspaces, Rect::default()),
                (Page::Templates, Rect::default()),
                (Page::Settings, Rect::default()),
            ],
            tabs: DetailTab::ALL.map(|tab| (tab, Rect::default())),
            nav: Rect::default(),
            file_area: Rect::default(),
            modal: Rect::default(),
        }
    }
}

fn color(rgb: Rgb) -> Style {
    if output::styled() {
        Style::default().fg(rgb.tui())
    } else {
        Style::default()
    }
}
fn primary() -> Style {
    color(PRIMARY).add_modifier(Modifier::BOLD)
}
fn accent() -> Style {
    color(ACCENT).add_modifier(Modifier::BOLD)
}
fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}
fn panel<'a>(title: impl Into<Line<'a>>, focused: bool) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(if focused { color(ACCENT) } else { dim() })
        .title(title)
}
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else if max <= 1 {
        "…".chars().take(max).collect()
    } else {
        text.chars()
            .take(max - 1)
            .chain(std::iter::once('…'))
            .collect()
    }
}
fn padding(len: usize) -> String {
    " ".repeat(len)
}

pub(super) fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.geometry = Geometry::default();
    if area.width < 22 || area.height < 7 {
        frame.render_widget(Paragraph::new("Resize terminal or press q to quit"), area);
        return;
    }
    let sections = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(2),
        Constraint::Length(2),
    ])
    .split(area);
    header(frame, sections[0], app);
    if sections[1].width >= 68 {
        let columns = Layout::horizontal([
            Constraint::Percentage(42),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(sections[1]);
        navigation(frame, columns[0], app);
        details(frame, columns[2], app);
    } else if app.focus == Focus::Navigation {
        navigation(frame, sections[1], app);
    } else {
        details(frame, sections[1], app);
    }
    footer(frame, sections[2], app);
    if let Some(dialog) = &app.dialog {
        app.geometry.modal = match dialog {
            Dialog::Form { form, .. } => form.render(frame, area),
            Dialog::Palette { query, selected } => palette(frame, area, app, query, *selected),
            Dialog::Confirm { prompt, .. } => modal(
                frame,
                area,
                "Confirm removal",
                vec![
                    Line::styled(output::safe(prompt), color(FAILURE)),
                    Line::default(),
                    Line::from(vec![
                        Span::styled(" y ", accent()),
                        Span::raw(" Remove permanently    "),
                        Span::styled("Esc / n ", dim()),
                        Span::raw("Cancel"),
                    ]),
                ],
                7,
            ),
            Dialog::Help => help(frame, area),
        };
    }
}

fn header(frame: &mut Frame, area: Rect, app: &mut App) {
    let top = Rect::new(area.x, area.y, area.width, 1);
    let lower = Rect::new(area.x, area.y + 1, area.width, 1);
    let columns = Layout::horizontal([
        Constraint::Length(9),
        Constraint::Length(14),
        Constraint::Length(13),
        Constraint::Length(12),
        Constraint::Min(0),
    ])
    .split(top);
    frame.render_widget(
        Paragraph::new(Line::styled(" benche", primary())),
        columns[0],
    );
    for (index, (page, label)) in [
        (Page::Workspaces, "1 Workspaces"),
        (Page::Templates, "2 Templates"),
        (Page::Settings, "3 Settings"),
    ]
    .into_iter()
    .enumerate()
    {
        let area = columns[index + 1];
        app.geometry.pages[index] = (page, area);
        let style = if app.page == page {
            accent().add_modifier(Modifier::UNDERLINED)
        } else {
            dim()
        };
        frame.render_widget(Paragraph::new(Line::styled(label, style)), area);
    }
    if columns[4].width > 0 {
        let total = app
            .snapshot
            .workspaces
            .iter()
            .fold(0u64, |sum, info| sum.saturating_add(info.stored_size));
        frame.render_widget(
            Paragraph::new(Line::styled(
                clip(
                    &format!("Stored {}", output::size(total)),
                    columns[4].width as usize,
                ),
                dim(),
            ))
            .right_aligned(),
            columns[4],
        );
    }
    let count = app.snapshot.workspaces.len();
    let open = app
        .snapshot
        .workspaces
        .iter()
        .filter(|info| info.state == "open")
        .count();
    let text = if app.searching || !app.search.is_empty() {
        Line::from(vec![
            Span::styled(" / ", accent()),
            Span::raw(output::safe(&app.search)),
            Span::styled(if app.searching { "▏" } else { "" }, accent()),
            Span::styled("  Esc clear", dim()),
        ])
    } else {
        Line::from(vec![
            Span::styled(format!(" {open} open"), color(SUCCESS)),
            Span::styled(
                format!("  ·  {} saved  ·  ", count.saturating_sub(open)),
                dim(),
            ),
            Span::raw(format!(
                "Working directory {}",
                output::safe(&output::location(&app.target))
            )),
        ])
    };
    frame.render_widget(Paragraph::new(text), lower);
}

fn navigation(frame: &mut Frame, area: Rect, app: &mut App) {
    let rows = app.rows();
    app.nav_selected = app.nav_selected.min(rows.len().saturating_sub(1));
    let title = match app.page {
        Page::Workspaces => format!(
            " Workspaces  ·  {}{} ",
            app.filter.label(),
            if app.flat { " / Flat" } else { "" }
        ),
        Page::Templates => " Templates ".into(),
        Page::Settings => " Settings ".into(),
    };
    let block = panel(
        Line::styled(title, primary()),
        app.focus == Focus::Navigation,
    );
    let inner = block.inner(area);
    app.geometry.nav = inner;
    let capacity = usize::from(inner.height);
    if app.nav_selected < app.nav_scroll {
        app.nav_scroll = app.nav_selected;
    }
    if capacity > 0 && app.nav_selected >= app.nav_scroll + capacity {
        app.nav_scroll = app.nav_selected + 1 - capacity;
    }
    app.nav_scroll = app
        .nav_scroll
        .min(rows.len().saturating_sub(capacity.max(1)));
    let mut lines = Vec::new();
    for (index, row) in rows.iter().enumerate().skip(app.nav_scroll).take(capacity) {
        lines.push(nav_line(
            app,
            row,
            index == app.nav_selected,
            usize::from(inner.width),
        ));
    }
    if lines.is_empty() {
        lines.push(Line::styled(
            if app.search.is_empty() && app.page == Page::Workspaces {
                " No workspaces. Press n or g to create one."
            } else {
                " No matching entries."
            },
            dim(),
        ));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn nav_line(app: &App, row: &NavRow, selected: bool, width: usize) -> Line<'static> {
    let indicator = if selected { "›" } else { " " };
    let mark = if row.marked { "✓ " } else { "  " };
    let mark_style = if row.marked { color(SUCCESS) } else { dim() };
    let marker = match row.kind {
        RowKind::Group => {
            if app.expanded.contains(row.key.trim_end_matches('/')) {
                "▾ "
            } else {
                "▸ "
            }
        }
        RowKind::Workspace if row.state == "open" => "● ",
        RowKind::Workspace if row.state == "closed" => "○ ",
        RowKind::Workspace => "◐ ",
        RowKind::Builtin => "◇ ",
        RowKind::Template => "▪ ",
        RowKind::Setting => "  ",
    };
    let marker_style = match row.kind {
        RowKind::Workspace if row.state == "open" => color(SUCCESS),
        RowKind::Workspace if row.state != "closed" => accent(),
        RowKind::Group | RowKind::Builtin => color(PRIMARY),
        _ => dim(),
    };
    let detail = match row.kind {
        RowKind::Workspace | RowKind::Group | RowKind::Template => output::size(row.bytes),
        RowKind::Builtin => "Built-in".into(),
        RowKind::Setting => String::new(),
    };
    let indent = row.depth.saturating_mul(2).min(width.saturating_sub(12));
    let detail_width = if width > 26 {
        detail.chars().count() + 1
    } else {
        0
    };
    let name_width = width.saturating_sub(6 + indent + detail_width);
    let name = clip(&output::safe(&row.label), name_width);
    let fill = name_width.saturating_sub(name.chars().count());
    let name_style = if selected {
        accent()
    } else if matches!(row.kind, RowKind::Group | RowKind::Builtin) {
        primary()
    } else {
        Style::default()
    };
    let mut spans = vec![
        Span::styled(format!("{indicator} "), accent()),
        Span::styled(mark, mark_style),
        Span::raw(padding(indent)),
        Span::styled(marker, marker_style),
        Span::styled(name, name_style),
    ];
    if detail_width > 0 {
        spans.push(Span::raw(padding(fill)));
        spans.push(Span::styled(format!(" {detail}"), dim()));
    }
    Line::from(spans)
}

fn details(frame: &mut Frame, area: Rect, app: &mut App) {
    let row = app.selected_row();
    let title = row.as_ref().map_or(" Details ".into(), |row| {
        format!(" {} ", output::safe(&row.key))
    });
    let block = panel(Line::styled(title, primary()), app.focus == Focus::Details);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    match row.as_ref().map(|row| row.kind) {
        Some(RowKind::Workspace) => workspace_details(frame, inner, app),
        Some(RowKind::Group) => {
            let row = row.unwrap();
            let names = app.group_names(row.key.trim_end_matches('/'));
            let open = names
                .iter()
                .filter(|name| app.workspace(name).is_some_and(|info| info.state == "open"))
                .count();
            let lines = vec![
                Line::styled(" Namespace", primary()),
                Line::default(),
                property("Workspaces", &names.len().to_string()),
                property("Open", &open.to_string()),
                property("Stored delta", &output::size(row.bytes)),
                Line::default(),
                Line::styled(
                    " Space selects all descendants. Enter expands the group.",
                    dim(),
                ),
            ];
            paragraph(frame, inner, lines, app.detail_scroll);
        }
        Some(RowKind::Builtin | RowKind::Template) => template_details(frame, inner, app),
        Some(RowKind::Setting) => settings_details(frame, inner, app),
        _ => {
            let lines = vec![
                Line::styled(" Start a project", primary()),
                Line::default(),
                Line::from(" n  Create a workspace"),
                Line::from(" g  Scaffold a project"),
                Line::from(" a  Import a reusable template"),
                Line::default(),
                Line::styled(" Ctrl+P opens the action palette.", dim()),
            ];
            paragraph(frame, inner, lines, 0);
        }
    }
}

fn property(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:17}"), dim()),
        Span::raw(output::safe(value)),
    ])
}

fn paragraph(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>, scroll: u16) {
    let max_scroll = (lines.len() as u16).saturating_sub(area.height);
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((scroll.min(max_scroll), 0)),
        area,
    );
}

fn workspace_details(frame: &mut Frame, area: Rect, app: &mut App) {
    let parts = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).split(area);
    let tabs = Layout::horizontal([Constraint::Percentage(25); 4]).split(parts[0]);
    for (index, tab) in DetailTab::ALL.into_iter().enumerate() {
        app.geometry.tabs[index] = (tab, tabs[index]);
        frame.render_widget(
            Paragraph::new(Line::styled(
                tab.name(),
                if app.tab == tab {
                    accent().add_modifier(Modifier::UNDERLINED)
                } else {
                    dim()
                },
            ))
            .centered(),
            tabs[index],
        );
    }
    match app.tab {
        DetailTab::Files => file_details(frame, parts[1], app),
        _ => {
            let Some(info) = app.selected_workspace() else {
                return;
            };
            let loaded = app
                .details
                .as_ref()
                .filter(|details| details.info.name == info.name);
            let info = loaded.map_or(info, |details| &details.info);
            let lines = match app.tab {
                DetailTab::Overview => overview(app, info),
                DetailTab::Config => configuration(info),
                DetailTab::History => {
                    if let Some(details) = loaded {
                        if details.history.is_empty() {
                            vec![Line::styled(" No history yet", dim())]
                        } else {
                            details
                                .history
                                .iter()
                                .rev()
                                .flat_map(|event| {
                                    let time = chrono::DateTime::<chrono::Utc>::from_timestamp(
                                        event.timestamp as i64,
                                        0,
                                    )
                                    .map_or_else(
                                        || event.timestamp.to_string(),
                                        |time| time.format("%Y-%m-%d %H:%M").to_string(),
                                    );
                                    [
                                        Line::from(vec![
                                            Span::styled(format!(" {time}  "), dim()),
                                            Span::styled(output::safe(&event.event), primary()),
                                        ]),
                                        Line::styled(
                                            format!("   {}", output::safe(&event.detail)),
                                            dim(),
                                        ),
                                    ]
                                })
                                .collect()
                        }
                    } else {
                        detail_loading(app)
                    }
                }
                DetailTab::Files => unreachable!(),
            };
            paragraph(frame, parts[1], lines, app.detail_scroll);
        }
    }
}

fn overview(app: &App, info: &InstanceInfo) -> Vec<Line<'static>> {
    let (status, rgb) = output::status_name(&info.state);
    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            Span::styled(
                format!(" {status} "),
                rgb.map_or_else(dim, color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if info.incognito {
                    "  Disposable"
                } else if info.path.as_ref() == Some(&app.target) {
                    "  Current directory"
                } else {
                    ""
                },
                accent(),
            ),
        ]),
        Line::default(),
        property(
            "Template",
            if info.adopted_baseline {
                "-"
            } else {
                &info.template
            },
        ),
        property(
            "Location",
            &info
                .path
                .as_ref()
                .map_or_else(|| "-".into(), |path| output::location(path)),
        ),
        property("Logical size", &output::size(info.logical_size)),
        property("Stored delta", &output::size(info.stored_size)),
    ];
    if let Some(spec) = &info.scaffold {
        lines.push(property("Language", spec.language.label()));
        lines.push(property("Framework", &spec.framework));
    }
    lines.push(Line::default());
    lines.push(Line::styled(
        if info.state == "open" {
            " c Save and close   t Capture template"
        } else if info.state == "closed" {
            " o Open   s Switch   r Rename   d Remove"
        } else {
            " R Recover interrupted operation"
        },
        dim(),
    ));
    lines
}

fn configuration(info: &InstanceInfo) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::default(),
        property(
            "Package manager",
            info.package_manager.as_deref().unwrap_or("-"),
        ),
    ];
    if let Some(spec) = &info.scaffold {
        lines.push(property("Language", spec.language.label()));
        lines.push(property("Framework", &spec.framework));
        if !spec.runtime.is_empty() {
            lines.push(property("Runtime", &spec.runtime));
            lines.push(property(
                "Source",
                if spec.typescript {
                    "TypeScript"
                } else {
                    "JavaScript"
                },
            ));
        }
        if !spec.build_tool.is_empty() {
            lines.push(property("Build tool", &spec.build_tool));
        }
    }
    lines.push(Line::default());
    lines.push(Line::styled(" Inclusions", primary()));
    if info.inclusions.is_empty() {
        lines.push(Line::styled("   All files", dim()));
    } else {
        lines.extend(
            info.inclusions
                .iter()
                .map(|path| Line::raw(format!("   {}", output::safe(path)))),
        );
    }
    lines.push(Line::default());
    lines.push(Line::styled(" Exclusions", primary()));
    if info.exclusions.is_empty() {
        lines.push(Line::styled("   None", dim()));
    } else {
        lines.extend(
            info.exclusions
                .iter()
                .map(|path| Line::raw(format!("   {}", output::safe(path)))),
        );
    }
    lines
}

fn detail_loading(app: &App) -> Vec<Line<'static>> {
    if let Some((name, message)) = &app.detail_error
        && app
            .selected_workspace()
            .is_some_and(|info| &info.name == name)
    {
        vec![
            Line::styled(output::safe(message), color(FAILURE)),
            Line::styled(" F5 to retry", dim()),
        ]
    } else {
        vec![Line::styled(" Reading workspace…", dim())]
    }
}

fn file_details(frame: &mut Frame, area: Rect, app: &mut App) {
    let parts = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
    app.geometry.file_area = parts[0];
    let capacity = parts[0].height as usize;
    let total = app.files().len();
    app.file_selected = app.file_selected.min(total.saturating_sub(1));
    if app.file_selected < app.file_scroll {
        app.file_scroll = app.file_selected;
    }
    if capacity > 0 && app.file_selected >= app.file_scroll + capacity {
        app.file_scroll = app.file_selected + 1 - capacity;
    }
    app.file_scroll = app.file_scroll.min(total.saturating_sub(capacity.max(1)));
    let mut lines: Vec<_> = app
        .files()
        .iter()
        .enumerate()
        .skip(app.file_scroll)
        .take(capacity)
        .map(|(index, (file, depth, branch))| {
            file_line(app, file, *depth, *branch, index == app.file_selected)
        })
        .collect();
    if lines.is_empty() {
        lines = if app.details.is_none() {
            detail_loading(app)
        } else {
            vec![Line::styled(" No matching files", dim())]
        };
    }
    frame.render_widget(Paragraph::new(lines), parts[0]);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" Enter ", accent()),
            Span::raw("Expand  "),
            Span::styled("x ", accent()),
            Span::raw(if app.hide_excluded {
                "Show excluded  "
            } else {
                "Hide excluded  "
            }),
            Span::styled("z ", accent()),
            Span::raw(if app.changed_only {
                "All files"
            } else {
                "Changes only"
            }),
        ])),
        parts[1],
    );
}

fn file_line(
    app: &App,
    file: &FileInfo,
    depth: usize,
    branch: bool,
    selected: bool,
) -> Line<'static> {
    let (symbol, style) = match file.state.as_str() {
        "added" => ("+", color(SUCCESS)),
        "modified" => ("~", color(ACCENT)),
        "deleted" => ("−", color(FAILURE)),
        "excluded" => ("×", dim()),
        _ => ("·", dim()),
    };
    let arrow = if branch {
        if app.expanded_files.contains(&file.path) {
            "▾ "
        } else {
            "▸ "
        }
    } else {
        "  "
    };
    let mut name = output::safe(file.path.rsplit('/').next().unwrap_or(&file.path));
    if file.kind == "directory" {
        name.push('/');
    }
    let style_name = if selected {
        accent()
    } else if file.kind == "directory" {
        primary()
    } else if file.state == "excluded" {
        dim()
    } else {
        Style::default()
    };
    let mut spans = vec![
        Span::styled(if selected { "› " } else { "  " }, accent()),
        Span::raw(padding(depth.saturating_mul(2).min(100))),
        Span::styled(format!("{symbol} "), style),
        Span::styled(arrow, dim()),
        Span::styled(name, style_name),
    ];
    if let Some(size) = file.size {
        spans.push(Span::styled(format!("  {}", output::size(size)), dim()));
    }
    if let Some(target) = &file.target {
        spans.push(Span::styled(format!(" → {}", output::safe(target)), dim()));
    }
    Line::from(spans)
}

fn template_details(frame: &mut Frame, area: Rect, app: &App) {
    let Some(row) = app.selected_row() else {
        return;
    };
    let mut lines = vec![Line::default()];
    if row.kind == RowKind::Builtin {
        if let Some(language) = benche::Language::from_name(&row.key) {
            let spec = benche::ScaffoldSpec::new(language);
            lines.push(Line::styled(
                format!(" {} starter", language.label()),
                primary(),
            ));
            lines.push(property("Default", "vanilla"));
            lines.push(property("Frameworks", &spec.frameworks().join(", ")));
            if !spec.build_tools().is_empty() {
                lines.push(property("Build tools", &spec.build_tools().join(", ")));
            }
            if language == benche::Language::Js {
                lines.push(property("Runtimes", "node, bun, deno"));
            }
            lines.push(Line::default());
            lines.push(Line::styled(
                " n Create with defaults   g Configure scaffold",
                dim(),
            ));
        }
    } else if let Some(info) = app.selected_template() {
        lines.push(property("Revision", &info.revision.to_string()));
        lines.push(property("Size", &output::size(info.logical_size)));
        let usage = app
            .snapshot
            .workspaces
            .iter()
            .filter(|workspace| workspace.template == row.key)
            .count();
        lines.push(property("Used by", &format!("{usage} workspaces")));
        lines.push(property(
            "Package manager",
            info.package_manager.as_deref().unwrap_or("-"),
        ));
        if let Some(description) = &info.description {
            lines.push(property("Description", description));
        }
        lines.push(property(
            "Inclusions",
            &if info.inclusions.is_empty() {
                "All files".into()
            } else {
                info.inclusions.join(", ")
            },
        ));
        lines.push(property(
            "Exclusions",
            &if info.exclusions.is_empty() {
                "-".into()
            } else {
                info.exclusions.join(", ")
            },
        ));
        lines.push(Line::default());
        lines.push(Line::styled(
            " n Create workspace   a Import   t Capture   d Remove",
            dim(),
        ));
    }
    paragraph(frame, area, lines, app.detail_scroll);
}

fn settings_details(frame: &mut Frame, area: Rect, app: &App) {
    let mut lines = vec![Line::default()];
    let key = app.selected_row().map(|row| row.key).unwrap_or_default();
    match key.as_str() {
        "target" => {
            lines.extend([
                property("Working directory", &output::location(&app.target)),
                property(
                    "Active workspace",
                    app.active().map_or("-", |info| &info.name),
                ),
                Line::default(),
                Line::styled(" Enter or p changes the default target directory.", dim()),
            ]);
        }
        "storage" => {
            let size: u64 = app
                .snapshot
                .workspaces
                .iter()
                .map(|info| info.stored_size)
                .sum();
            lines.extend([
                property("Location", &output::location(&app.snapshot.storage)),
                property("Stored delta", &output::size(size)),
                property("Workspaces", &app.snapshot.workspaces.len().to_string()),
                property("Templates", &app.snapshot.templates.len().to_string()),
                Line::default(),
                Line::styled(" Enter or m moves the verified store.", dim()),
            ]);
        }
        "recover" => {
            let pending = app
                .snapshot
                .workspaces
                .iter()
                .filter(|info| !matches!(info.state.as_str(), "open" | "closed"))
                .count();
            lines.extend([
                property("Pending operations", &pending.to_string()),
                Line::default(),
                Line::styled(" Enter or R resumes interrupted operations.", dim()),
            ]);
        }
        _ => {
            lines.extend([
                property(
                    "Active workspace",
                    app.active().map_or("-", |info| &info.name),
                ),
                Line::default(),
                Line::styled(" Enter or u recreates the development environment.", dim()),
            ]);
        }
    }
    paragraph(frame, area, lines, app.detail_scroll);
}

fn footer(frame: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).split(area);
    let status = if let Some((_, label, _)) = &app.worker {
        let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][app.tick % 10];
        Line::styled(format!(" {spinner} {label}…"), accent())
    } else {
        let marks = match app.page {
            Page::Workspaces => app.marked.len(),
            Page::Templates => app.marked_templates.len(),
            _ => 0,
        };
        Line::from(vec![
            Span::styled(
                format!(" {}", output::safe(&app.status)),
                if app.failure {
                    color(FAILURE)
                } else if app.status == "Ready" {
                    dim()
                } else {
                    color(SUCCESS)
                },
            ),
            Span::styled(
                if marks > 0 {
                    format!("  ·  {marks} selected")
                } else {
                    String::new()
                },
                accent(),
            ),
        ])
    };
    frame.render_widget(Paragraph::new(status), rows[0]);
    let hints = match app.page {
        Page::Workspaces => [
            ("n", "New"),
            ("g", "Scaffold"),
            ("o", "Open"),
            ("s", "Switch"),
            ("c", "Close"),
            ("/", "Search"),
        ]
        .as_slice(),
        Page::Templates => [
            ("a", "Import"),
            ("t", "Capture"),
            ("n", "Create"),
            ("d", "Remove"),
            ("/", "Search"),
        ]
        .as_slice(),
        Page::Settings => [
            ("p", "Directory"),
            ("m", "Storage"),
            ("R", "Recover"),
            ("u", "Setup"),
        ]
        .as_slice(),
    };
    let mut spans = Vec::new();
    for (key, label) in hints {
        spans.push(Span::styled(format!(" {key} "), accent()));
        spans.push(Span::styled(*label, dim()));
    }
    spans.extend([
        Span::styled("  Ctrl+P ", accent()),
        Span::styled("Actions", dim()),
        Span::styled("  ? ", accent()),
        Span::styled("Help", dim()),
        Span::styled("  q ", accent()),
        Span::styled("Quit", dim()),
    ]);
    frame.render_widget(Paragraph::new(Line::from(spans)), rows[1]);
}

fn modal(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    lines: Vec<Line<'static>>,
    height: u16,
) -> Rect {
    let width = area.width.min(72);
    let height = area.height.min(height);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines)
            .block(panel(Line::styled(format!(" {title} "), primary()), true))
            .wrap(Wrap { trim: false }),
        rect,
    );
    rect
}

fn palette(frame: &mut Frame, area: Rect, app: &App, query: &str, selected: usize) -> Rect {
    let actions = app.palette_actions(query);
    let height = area.height.min(22);
    let visible = usize::from(height.saturating_sub(5));
    let start = selected.saturating_add(1).saturating_sub(visible);
    let mut lines = vec![
        Line::from(vec![
            Span::styled(" / ", accent()),
            Span::raw(output::safe(query)),
            Span::styled("▏", accent()),
        ]),
        Line::default(),
    ];
    for (index, action) in actions.iter().enumerate().skip(start).take(visible) {
        lines.push(Line::from(vec![
            Span::styled(if index == selected { " › " } else { "   " }, accent()),
            Span::styled(
                action.label(),
                if index == selected {
                    accent()
                } else {
                    Style::default()
                },
            ),
            Span::styled(format!("  [{}]", action.shortcut()), dim()),
        ]));
    }
    lines.push(Line::styled(
        " ↑↓ navigate   Enter select   Esc cancel",
        dim(),
    ));
    modal(frame, area, "Actions", lines, height)
}

fn help(frame: &mut Frame, area: Rect) -> Rect {
    modal(
        frame,
        area,
        "Keyboard shortcuts",
        vec![
            Line::styled(" Navigation", primary()),
            property("1 / 2 / 3", "Workspaces / Templates / Settings"),
            property("Tab", "Focus navigation or details"),
            property("↑↓ / j k", "Move selection"),
            property("Enter", "Expand group, focus details or submit form"),
            property("[ / ]", "Previous / next detail tab"),
            property("/ · Esc", "Search · clear search and selection"),
            property("f / v", "Filter state / toggle flat list"),
            property("Space", "Select workspaces or entire groups"),
            property("Ctrl+P", "Action palette"),
            Line::styled(" Workspace actions", primary()),
            property("n / g", "Create / scaffold"),
            property("o / s / c", "Open / switch / close"),
            property("r / d", "Rename / remove"),
            property("a / t", "Import / capture template"),
            property("i / x / z", "Files / excluded / changed only"),
            property("F5 / R", "Refresh / recover"),
            property("p / m / u", "Target / storage / environment"),
            Line::styled(" Esc closes help · q exits", dim()),
        ],
        23,
    )
}
