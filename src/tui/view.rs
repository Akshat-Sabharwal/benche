use super::{Action, App, DetailTab, Dialog, Focus, NavRow, Page, RowKind};
use crate::{
    output,
    palette::{ACCENT, FAILURE, PRIMARY, Rgb, SUCCESS},
};
use benche::{FileChange, FileInfo, InstanceInfo, WorkspaceLog};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph, Wrap},
};

const TILE_HEIGHT: u16 = 4;

fn grid_height(rows: usize, sectioned: bool) -> u16 {
    rows as u16 * (TILE_HEIGHT + 1) + u16::from(sectioned)
}

fn column_gap(width: u16) -> u16 {
    match width {
        110.. => 4,
        74.. => 3,
        _ => 2,
    }
}

#[derive(Default)]
pub(super) struct Geometry {
    pub pages: Vec<(Page, Rect)>,
    pub tabs: Vec<(DetailTab, Rect)>,
    pub nav: Rect,
    pub tiles: Vec<(usize, Rect)>,
    pub tile_rows: Vec<std::ops::Range<usize>>,
    pub back: Rect,
    pub content: Rect,
    pub file_area: Rect,
    pub modal: Rect,
    pub categories: Vec<(usize, Rect)>,
    pub commands: Vec<(Action, Rect)>,
}

fn color(rgb: Rgb) -> Style {
    if output::styled() {
        Style::default().fg(rgb.tui())
    } else {
        Style::default()
    }
}
pub(super) fn primary() -> Style {
    color(PRIMARY).add_modifier(Modifier::BOLD)
}
pub(super) fn accent() -> Style {
    color(ACCENT).add_modifier(Modifier::BOLD)
}
pub(super) fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}
pub(super) fn panel<'a>(title: impl Into<Line<'a>>, focused: bool) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .padding(Padding::horizontal(1))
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

pub(super) fn draw(frame: &mut Frame, app: &mut App) {
    let screen = frame.area();
    app.geometry = Geometry::default();
    if screen.width < 26 || screen.height < 7 {
        frame.render_widget(Paragraph::new("Resize terminal or press q to quit"), screen);
        return;
    }
    let area = if screen.width >= 50 && screen.height >= 24 {
        let sides = if screen.width >= 82 { 2 } else { 1 };
        let vertical = u16::from(screen.height >= 30);
        let border = panel("", false).padding(Padding::new(sides, sides, vertical, vertical));
        let inner = border.inner(screen);
        frame.render_widget(border, screen);
        inner
    } else {
        screen.inner(Margin {
            horizontal: if screen.width < 50 { 1 } else { 2 },
            vertical: 0,
        })
    };
    let [top, body, _, bottom] = Layout::vertical([
        Constraint::Length(if area.height >= 15 { 2 } else { 1 }),
        Constraint::Min(2),
        Constraint::Length(u16::from(area.height >= 24)),
        Constraint::Length(if area.height >= 12 { 2 } else { 1 }),
    ])
    .areas(area);
    header(frame, top, app);
    let rows = app.rows();
    app.nav_selected = app.nav_selected.min(rows.len().saturating_sub(1));
    let compact = body.height < 13;
    let show_nav = !app.zoom && (!compact || app.focus == Focus::Navigation);
    let show_details = app.zoom || !compact || app.focus == Focus::Details;
    let mut detail = body;
    if show_nav {
        let columns = ((body.width + 2) / 26).clamp(1, 6) as usize;
        let groups = rows.partition_point(|row| row.kind == RowKind::Group);
        let split = groups > 0 && groups < rows.len();
        // A partial group row never shares its remaining cells with workspaces.
        for section in [0..groups, groups..rows.len()] {
            let end = section.end;
            app.geometry
                .tile_rows
                .extend(section.step_by(columns).map(|i| i..(i + columns).min(end)));
        }
        let heading = u16::from(groups > 0);
        let max_height = if show_details {
            // Keep both sections in view on a standard 80 × 24 terminal.
            let minimum = if split && body.height >= 17 {
                2 * (TILE_HEIGHT + 1)
            } else {
                0
            };
            body.height.saturating_sub(12 + heading).max(minimum)
        } else {
            body.height.saturating_sub(heading)
        };
        let visible_rows = (max_height / (TILE_HEIGHT + 1)).max(1) as usize;
        let count = app.geometry.tile_rows.len().min(visible_rows);
        let height = if !show_details {
            body.height
        } else if count == 0 {
            2
        } else {
            let required = grid_height(count, groups > 0);
            // Reserve a divider and eight lines of details before adding padding.
            let extra = body
                .height
                .saturating_sub(required + 9)
                .min(1 + u16::from(split));
            required + extra
        };
        let [nav, _, rest] = Layout::vertical([
            Constraint::Length(height),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(body);
        navigation(frame, nav, app, &rows, columns, count, groups > 0);
        detail = rest;
    }
    if show_details {
        details(frame, detail, app, rows.get(app.nav_selected));
    }
    footer(frame, bottom, app);
    let area = screen;
    if let Some(dialog) = &app.dialog {
        app.geometry.modal = match dialog {
            Dialog::Form { form, .. } => form.render(frame, area),
            Dialog::Palette {
                section,
                query,
                selected,
            } => {
                let actions = app.palette_actions(*section, query);
                palette(
                    frame,
                    area,
                    &mut app.geometry,
                    &actions,
                    *section,
                    query,
                    *selected,
                )
            }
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

fn tab_style(active: bool) -> Style {
    if active {
        accent().add_modifier(Modifier::UNDERLINED)
    } else {
        dim()
    }
}

fn header(frame: &mut Frame, area: Rect, app: &mut App) {
    let small = area.width < 44;
    let mut x = area.x;
    if !small {
        frame.render_widget(Paragraph::new(Line::styled("benche", primary())), area);
        x += 10;
    }
    let labels = if area.width < 33 {
        ["1 Work", "2 Tpl", "3 Set"]
    } else {
        ["Workspaces", "Templates", "Settings"]
    };
    for (page, label) in [Page::Workspaces, Page::Templates, Page::Settings]
        .into_iter()
        .zip(labels)
    {
        let rect = Rect::new(x, area.y, label.len() as u16, 1);
        app.geometry.pages.push((page, rect));
        frame.render_widget(
            Paragraph::new(Line::styled(label, tab_style(app.page == page))),
            rect,
        );
        x = rect.right() + if small { 2 } else { 3 };
    }
}

fn navigation(
    frame: &mut Frame,
    area: Rect,
    app: &mut App,
    rows: &[NavRow],
    columns: usize,
    count: usize,
    sectioned: bool,
) {
    app.geometry.nav = area;
    let tile_rows = &app.geometry.tile_rows;
    let row = tile_rows.partition_point(|range| range.end <= app.nav_selected);
    app.nav_scroll = app
        .nav_scroll
        .min(row)
        .max((row + 1).saturating_sub(count))
        .min(tile_rows.len().saturating_sub(count));
    let visible = &tile_rows[app.nav_scroll..app.nav_scroll + count];
    let start = visible.first().map_or(0, |range| range.start);
    let end = visible.last().map_or(0, |range| range.end);
    let pos = if end < rows.len() || start > 0 {
        format!("{}–{end} of {} tiles", start + 1, rows.len())
    } else {
        String::new()
    };
    let [title, position] = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(pos.chars().count() as u16),
    ])
    .areas(Rect { height: 1, ..area });
    let label = if app.searching || !app.search.is_empty() {
        Line::from(vec![
            Span::styled("/ ", accent()),
            Span::raw(output::safe(&app.search)),
            Span::styled(if app.searching { "▏" } else { "" }, accent()),
            Span::styled("   Esc clear", dim()),
        ])
    } else if let Some(scope) = app.current_scope().map(str::to_owned) {
        app.geometry.back = title;
        Line::from(vec![
            Span::styled("‹  ", accent()),
            Span::styled(output::safe(&scope.replace(':', " / ")), primary()),
            Span::styled("   Backspace to return", dim()),
        ])
    } else {
        match app.page {
            Page::Workspaces if app.snapshot.workspaces.is_empty() => {
                Line::styled("Start a project", primary())
            }
            Page::Workspaces => {
                let open = app
                    .snapshot
                    .workspaces
                    .iter()
                    .filter(|w| w.state == "open")
                    .count();
                let filter = if app.filter == super::Filter::All {
                    String::new()
                } else {
                    format!("    Filter  {}", app.filter.label())
                };
                Line::from(vec![
                    Span::styled(
                        if app.snapshot.workspaces.len() == 1 {
                            "1 workspace".to_owned()
                        } else {
                            format!("{} workspaces", app.snapshot.workspaces.len())
                        },
                        primary(),
                    ),
                    Span::styled(
                        format!("   {open} open"),
                        if open > 0 { color(SUCCESS) } else { dim() },
                    ),
                    Span::styled(filter, accent()),
                    Span::styled(if app.flat { "    Flat" } else { "" }, dim()),
                ])
            }
            Page::Templates => Line::styled(
                if app.builtins {
                    "Built-in starters    b  Saved templates"
                } else {
                    "Saved templates    b  Built-in starters"
                },
                primary(),
            ),
            Page::Settings => Line::styled("Preferences and maintenance", primary()),
        }
    };
    frame.render_widget(Paragraph::new(label), title);
    frame.render_widget(
        Paragraph::new(Line::styled(pos, dim())).right_aligned(),
        position,
    );
    if rows.is_empty() {
        let msg = if app.page == Page::Workspaces && app.snapshot.workspaces.is_empty() {
            "No workspaces yet. Press n to create one."
        } else {
            "No matches. Clear the search or change the filter."
        };
        frame.render_widget(
            Paragraph::new(Line::styled(msg, dim())),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
        return;
    }
    let widths = Layout::horizontal(vec![Constraint::Fill(1); columns])
        .spacing(column_gap(area.width))
        .split(area);
    let extra = area.height.saturating_sub(grid_height(count, sectioned));
    let between_sections =
        u16::from(extra > 0 && sectioned && rows[start].kind != rows[end - 1].kind);
    let mut y = area.y + 1 + u16::from(extra > between_sections);
    let mut previous = None;
    for indices in visible {
        let kind = rows[indices.start].kind;
        if sectioned && previous != Some(kind) {
            if previous.is_some() {
                y += between_sections;
            }
            let label = match kind {
                RowKind::Group => "Groups",
                RowKind::Template => "Templates",
                _ => "Workspaces",
            };
            let rule = "─".repeat((area.width as usize).saturating_sub(label.len() + 1));
            let heading = Line::from(vec![
                Span::styled(label, primary()),
                Span::styled(format!(" {rule}"), dim()),
            ]);
            frame.render_widget(Paragraph::new(heading), Rect::new(area.x, y, area.width, 1));
        }
        previous = Some(kind);
        let tile_y = y + u16::from(sectioned);
        for (column, index) in indices.clone().enumerate() {
            let slot = widths[column];
            let rect = Rect::new(
                slot.x,
                tile_y,
                slot.width,
                TILE_HEIGHT.min(area.bottom().saturating_sub(tile_y)),
            );
            app.geometry.tiles.push((index, rect));
            tile(frame, rect, &rows[index], app, index == app.nav_selected);
        }
        y += TILE_HEIGHT + 1;
    }
}

fn tile(frame: &mut Frame, area: Rect, row: &NavRow, app: &App, selected: bool) {
    let focused = selected && app.focus == Focus::Navigation;
    let block = if row.kind == RowKind::Group {
        panel("", focused).border_type(BorderType::Double)
    } else {
        panel("", focused)
    };
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let marker = if row.marked {
        "✓ "
    } else if selected {
        "› "
    } else {
        "  "
    };
    let title = Line::from(vec![
        Span::styled(marker, if row.marked { color(SUCCESS) } else { accent() }),
        Span::styled(
            clip(
                &output::safe(&row.label),
                inner.width.saturating_sub(2) as usize,
            ),
            if selected { accent() } else { primary() },
        ),
    ]);
    let caption = match row.kind {
        RowKind::Start(action) => Line::from(vec![
            Span::styled(format!("  {}  ", action.shortcut()), accent()),
            Span::styled(
                match action {
                    Action::Create => "New workspace",
                    Action::Scaffold => "Language tools",
                    _ => "From directory",
                },
                dim(),
            ),
        ]),
        RowKind::Workspace => {
            let (state, rgb) = output::status_name(&row.state);
            let current = app
                .workspace(&row.key)
                .is_some_and(|w| w.path.as_ref() == Some(&app.target));
            let suffix = if current {
                "current".to_owned()
            } else {
                output::size(row.bytes)
            };
            Line::from(vec![
                Span::styled(format!("  {state}"), rgb.map_or_else(dim, color)),
                Span::styled(format!("  ·  {suffix}"), dim()),
            ])
        }
        RowKind::Group if app.page == Page::Templates => Line::styled(
            format!(
                "  Group  ·  {} revisions",
                app.template_members(row.key.trim_end_matches('/')).len()
            ),
            primary(),
        ),
        RowKind::Group => {
            let count = app.group_names(row.key.trim_end_matches('/')).len();
            Line::styled(
                format!(
                    "  {count} {}  ·  {}",
                    if count == 1 { "space" } else { "spaces" },
                    output::size(row.bytes)
                ),
                dim(),
            )
        }
        RowKind::Builtin => Line::styled("  Built-in starter", dim()),
        RowKind::Template => {
            Line::styled(format!("  Saved  ·  {}", output::size(row.bytes)), dim())
        }
        RowKind::Setting => Line::styled(
            match row.key.as_str() {
                "target" => "  Change directory",
                "storage" => "  Move store",
                "recover" => "  Resume operations",
                _ => "  Prepare tools",
            },
            dim(),
        ),
    };
    frame.render_widget(Paragraph::new(vec![title, caption]), inner);
}

fn details(frame: &mut Frame, area: Rect, app: &mut App, row: Option<&NavRow>) {
    let Some(row) = row else {
        return;
    };
    let [heading, _, content] = Layout::vertical([
        Constraint::Length(if area.width < 52 && row.kind == RowKind::Workspace {
            2
        } else {
            1
        }),
        Constraint::Length(u16::from(area.height >= 8)),
        Constraint::Min(0),
    ])
    .areas(area);
    app.geometry.content = content;
    let mut name_area = Rect {
        height: 1,
        ..heading
    };
    if row.kind == RowKind::Workspace {
        let has_git = match &app.workspace_log {
            Some(Ok(log)) => matches!(log, WorkspaceLog::Git(_)),
            _ => app.selected_workspace().is_some_and(|info| info.has_git),
        };
        let gap = if heading.width < 27 { 1 } else { 3 };
        let width = 13 + DetailTab::Log.name(has_git).len() as u16 + 2 * gap;
        let mut x = if heading.height == 2 {
            heading.x
        } else {
            heading.right().saturating_sub(width)
        };
        if heading.height == 1 {
            name_area.width = x.saturating_sub(heading.x + 2);
        }
        for tab in DetailTab::ALL {
            let rect = Rect::new(x, heading.bottom() - 1, tab.name(has_git).len() as u16, 1);
            app.geometry.tabs.push((tab, rect));
            frame.render_widget(
                Paragraph::new(Line::styled(tab.name(has_git), tab_style(app.tab == tab))),
                rect,
            );
            x = rect.right() + gap;
        }
    }
    let name = if matches!(
        row.kind,
        RowKind::Setting | RowKind::Builtin | RowKind::Start(_)
    ) {
        &row.label
    } else {
        &row.key
    };
    let marker = if app.focus == Focus::Details {
        "› "
    } else {
        ""
    };
    frame.render_widget(
        Paragraph::new(Line::styled(
            clip(
                &format!("{marker}{}", output::safe(name)),
                name_area.width as usize,
            ),
            primary(),
        )),
        name_area,
    );
    match row.kind {
        RowKind::Start(action) => {
            let message = match action {
                Action::Create => {
                    "Start empty or use a saved template. Benche leaves existing files in place if the directory is already populated."
                }
                Action::Scaffold => {
                    "Choose a language, runtime and tools. Benche sets up the project with empty source files."
                }
                _ => "Save a local directory as a template to reuse its files and settings.",
            };
            app.detail_scroll = paragraph(
                frame,
                content,
                vec![
                    Line::from(message),
                    Line::default(),
                    property("Directory", &output::location(&app.target)),
                    Line::styled("Press Enter to begin.", dim()),
                ],
                app.detail_scroll,
            );
        }
        RowKind::Workspace => match app.tab {
            DetailTab::Overview => overview(frame, content, app),
            DetailTab::Files => file_details(frame, content, app),
            DetailTab::Log => workspace_log(frame, content, app),
        },
        RowKind::Group if app.page == Page::Templates => {
            let names = app.template_members(row.key.trim_end_matches('/'));
            app.detail_scroll = paragraph(
                frame,
                content,
                vec![
                    property("Revisions", &names.len().to_string()),
                    property("Size", &output::size(row.bytes)),
                    Line::styled(
                        "Enter opens this group. Space selects its revisions.",
                        dim(),
                    ),
                ],
                app.detail_scroll,
            );
        }
        RowKind::Group => {
            let names = app.group_names(row.key.trim_end_matches('/'));
            let open = names
                .iter()
                .filter(|name| app.workspace(name).is_some_and(|info| info.state == "open"))
                .count();
            let lines = vec![
                property("Workspaces", &names.len().to_string()),
                property("Open", &open.to_string()),
                property("Stored delta", &output::size(row.bytes)),
                Line::default(),
                Line::styled(
                    "Enter opens this group. Space selects all its workspaces.",
                    dim(),
                ),
            ];
            app.detail_scroll = paragraph(frame, content, lines, app.detail_scroll);
        }
        RowKind::Builtin | RowKind::Template => template_details(frame, content, app),
        RowKind::Setting => settings_details(frame, content, app),
    }
}

fn property(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label:18}"), dim()),
        Span::raw(output::safe(value)),
    ])
}

fn paragraph(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>, scroll: u16) -> u16 {
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
    let max_scroll = paragraph
        .line_count(area.width)
        .saturating_sub(area.height as usize);
    let scroll = scroll.min(max_scroll.min(u16::MAX as usize) as u16);
    frame.render_widget(paragraph.scroll((scroll, 0)), area);
    scroll
}

fn overview(frame: &mut Frame, area: Rect, app: &mut App) {
    let Some(info) = app.selected_workspace() else {
        return;
    };
    let (status, rgb) = output::status_name(&info.state);
    let mut project = vec![
        Line::from(vec![
            Span::styled(format!("{:18}", "State"), dim()),
            Span::styled(status.to_owned(), rgb.map_or_else(dim, color)),
            Span::styled(
                if info.incognito {
                    "  Disposable"
                } else if info.path.as_ref() == Some(&app.target) {
                    "  Current"
                } else {
                    ""
                },
                accent(),
            ),
        ]),
        property(
            if info.path.is_some() {
                "Location"
            } else {
                "Open target"
            },
            &output::location(info.path.as_ref().unwrap_or(&app.target)),
        ),
        property(
            "Template",
            if info.adopted_baseline {
                "-"
            } else {
                &info.template
            },
        ),
    ];
    let mut secondary = configuration(info);
    let storage = [
        property("Saved size", &output::size(info.logical_size)),
        property("Stored delta", &output::size(info.stored_size)),
    ];
    let title = if secondary.is_empty() {
        secondary.extend(storage);
        "Storage"
    } else {
        project.extend(storage);
        "Configuration"
    };
    if area.width >= 74 && area.height >= 5 {
        let [left, right] = Layout::horizontal([Constraint::Percentage(55), Constraint::Fill(1)])
            .spacing(column_gap(area.width))
            .areas(area);
        let scroll = app.detail_scroll;
        app.detail_scroll = section(frame, left, "Workspace", project, scroll)
            .max(section(frame, right, title, secondary, scroll));
    } else {
        project.push(Line::default());
        project.push(Line::styled(title, primary()));
        project.extend(secondary);
        app.detail_scroll = paragraph(frame, area, project, app.detail_scroll);
    }
}

fn section(
    frame: &mut Frame,
    rect: Rect,
    title: &str,
    lines: Vec<Line<'static>>,
    scroll: u16,
) -> u16 {
    let rect = Rect {
        height: rect.height.min(10),
        ..rect
    };
    let block = if rect.height >= 9 {
        panel(Line::styled(format!(" {title} "), primary()), false)
            .padding(Padding::new(2, 2, 1, 0))
    } else {
        Block::default().title(Line::styled(title.to_owned(), primary()))
    };
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    paragraph(frame, inner, lines, scroll)
}

fn configuration(info: &InstanceInfo) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if let Some(manager) = &info.package_manager {
        lines.push(property("Package manager", manager));
    }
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
    lines
}

fn workspace_log(frame: &mut Frame, area: Rect, app: &mut App) {
    let entries = match &app.workspace_log {
        Some(Ok(WorkspaceLog::Spacelog(history))) => {
            let mut lines = Vec::new();
            for batch in history {
                let stamp = batch
                    .saved_at
                    .and_then(|s| chrono::DateTime::from_timestamp(s as i64, 0))
                    .map_or_else(
                        || "Pending".into(),
                        |date| date.format("%Y-%m-%d  %H:%M UTC").to_string(),
                    );
                lines.push(Line::styled(stamp, primary()));
                for (path, kind) in &batch.files {
                    let (label, style) = match kind {
                        FileChange::Created => ("Created", color(SUCCESS)),
                        FileChange::Modified => ("Modified", color(ACCENT)),
                        FileChange::Deleted => ("Deleted", color(FAILURE)),
                    };
                    lines.push(Line::from(vec![
                        Span::styled(format!("  {label:<11}"), style),
                        Span::raw(output::safe(path)),
                    ]));
                }
                lines.push(Line::default());
            }
            if lines.is_empty() {
                lines.push(Line::styled(
                    "No file changes since the initial snapshot.",
                    dim(),
                ));
            }
            app.detail_scroll = paragraph(frame, area, lines, app.detail_scroll);
            return;
        }
        Some(Ok(WorkspaceLog::Git(entries))) if !entries.is_empty() => entries,
        result => {
            let message = match result {
                None => Line::styled("Reading log…", dim()),
                Some(Ok(_)) => Line::styled("No commits yet.", dim()),
                Some(Err(err)) => Line::styled(output::safe(&format!("{err:#}")), color(FAILURE)),
            };
            paragraph(frame, area, vec![message], 0);
            return;
        }
    };
    let wide = area.width >= 70;
    let height = if wide { 1 } else { 2 };
    let capacity = (area.height as usize / height).max(1);
    app.detail_scroll = app
        .detail_scroll
        .min(entries.len().saturating_sub(capacity) as u16);
    let mut lines = Vec::new();
    for entry in entries
        .iter()
        .skip(app.detail_scroll as usize)
        .take(capacity)
    {
        let hash = Span::styled(format!("{:9} ", output::safe(&entry.hash)), accent());
        let date = Span::styled(output::safe(&entry.date), dim());
        let author = output::safe(&entry.author);
        let subject = output::safe(&entry.subject);
        if wide {
            let width = area.width as usize - 42;
            lines.push(Line::from(vec![
                hash,
                Span::raw(format!("{:width$}  ", clip(&subject, width))),
                Span::styled(format!("{:18}  ", clip(&author, 18)), dim()),
                date,
            ]));
        } else {
            lines.push(Line::from(vec![
                hash,
                Span::raw(clip(&subject, area.width.saturating_sub(10) as usize)),
            ]));
            lines.push(Line::from(vec![
                date,
                Span::styled(format!("  {author}"), dim()),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn file_details(frame: &mut Frame, area: Rect, app: &mut App) {
    let [tree, legend] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
    app.geometry.file_area = tree;
    let capacity = tree.height as usize;
    let files = app.files();
    let total = files.len();
    let selected = app.file_selected.min(total.saturating_sub(1));
    let scroll = app
        .file_scroll
        .min(selected)
        .max((selected + 1).saturating_sub(capacity))
        .min(total.saturating_sub(capacity));
    let mut lines: Vec<_> = files
        .iter()
        .enumerate()
        .skip(scroll)
        .take(capacity)
        .map(|(index, (file, guide, branch))| {
            file_line(
                app,
                file,
                guide,
                *branch,
                index == selected,
                tree.width as usize,
            )
        })
        .collect();
    app.file_scroll = scroll;
    app.file_selected = selected;
    if lines.is_empty() {
        lines.push(match &app.snapshot_files {
            None => Line::styled("Reading files…", dim()),
            Some(Err(err)) => Line::styled(output::safe(&format!("{err:#}")), color(FAILURE)),
            Some(Ok(files)) if files.children("").is_empty() => {
                Line::styled("This workspace is empty.", dim())
            }
            _ => Line::styled(
                "All files are hidden. Press x to show excluded files.",
                dim(),
            ),
        });
    }
    frame.render_widget(Paragraph::new(lines), tree);
    let mut hints = vec![Span::styled("Grey = excluded", excluded_style())];
    if area.width >= 30 {
        hints.push(Span::styled("    x ", accent()));
        hints.push(Span::styled(
            if app.hide_excluded { "Show" } else { "Hide" },
            dim(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(hints)), legend);
}

fn excluded_style() -> Style {
    if output::styled() {
        Style::default().fg(ratatui::style::Color::Rgb(133, 133, 133))
    } else {
        dim()
    }
}

fn file_line(
    app: &App,
    file: &FileInfo,
    guide: &str,
    branch: bool,
    selected: bool,
    width: usize,
) -> Line<'static> {
    let excluded = file.state == "excluded";
    let arrow = if !branch {
        "  "
    } else if app.expanded_files.contains(&file.path) {
        "▾ "
    } else {
        "▸ "
    };
    let mut name = output::safe(file.path.rsplit('/').next().unwrap_or(&file.path));
    if file.kind == "directory" {
        name.push('/');
    }
    if let Some(target) = &file.target {
        name.push_str(&format!(" → {}", output::safe(target)));
    }
    let style = if excluded {
        excluded_style()
    } else if selected && app.focus == Focus::Details {
        accent()
    } else if file.kind == "directory" {
        primary()
    } else {
        Style::default()
    };
    let indent = guide.chars().count().min(width.saturating_sub(18));
    let guide: String = guide
        .chars()
        .skip(guide.chars().count().saturating_sub(indent))
        .collect();
    let suffix = file.size.map(output::size).unwrap_or_default();
    let room = width.saturating_sub(indent + 4 + suffix.len());
    let name = clip(&name, room.saturating_sub(1));
    Line::from(vec![
        Span::styled(
            if selected && app.focus == Focus::Details {
                "› "
            } else {
                "  "
            },
            accent(),
        ),
        Span::styled(guide, dim()),
        Span::styled(arrow, dim()),
        Span::styled(format!("{name:room$}"), style),
        Span::styled(suffix, dim()),
    ])
}

fn template_details(frame: &mut Frame, area: Rect, app: &mut App) {
    let Some(row) = app.selected_row() else {
        return;
    };
    let mut lines = Vec::new();
    if row.kind == RowKind::Builtin {
        if let Some(language) = benche::Language::from_name(&row.key) {
            let spec = benche::ScaffoldSpec::new(language);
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
                "n Create with defaults   g Configure scaffold",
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
            "n Create workspace   a Import   t Capture   d Remove",
            dim(),
        ));
    }
    app.detail_scroll = paragraph(frame, area, lines, app.detail_scroll);
}

fn settings_details(frame: &mut Frame, area: Rect, app: &mut App) {
    let mut lines = Vec::new();
    let key = app.selected_row().map(|row| row.key).unwrap_or_default();
    match key.as_str() {
        "target" => {
            lines.extend([
                property("Location", &output::location(&app.target)),
                property(
                    "Active workspace",
                    app.active().map_or("-", |info| &info.name),
                ),
                Line::default(),
                Line::styled("Enter or p changes the default target directory.", dim()),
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
                Line::styled("Enter or m moves the verified store.", dim()),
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
                Line::styled("Enter or R resumes interrupted operations.", dim()),
            ]);
        }
        _ => {
            lines.extend([
                property(
                    "Active workspace",
                    app.active().map_or("-", |info| &info.name),
                ),
                Line::default(),
                Line::styled("Enter or u recreates the development environment.", dim()),
            ]);
        }
    }
    app.detail_scroll = paragraph(frame, area, lines, app.detail_scroll);
}

fn footer(frame: &mut Frame, area: Rect, app: &App) {
    let [message, tips] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let marks = match app.page {
        Page::Workspaces => app.marked.len(),
        Page::Templates => app.marked_templates.len(),
        Page::Settings => 0,
    };
    let status = if let Some((_, label)) = &app.worker {
        let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][app.tick % 10];
        Line::styled(format!("{spinner} {label}…"), accent())
    } else if app.failure {
        Line::styled(output::safe(&app.status), color(FAILURE))
    } else if marks > 0 {
        Line::styled(
            format!("{marks} selected    Esc clears selection"),
            accent(),
        )
    } else if app.status != "Ready" {
        Line::styled(output::safe(&app.status), color(SUCCESS))
    } else if let Some(info) = app.selected_workspace() {
        let actions = match info.state.as_str() {
            _ if app.focus == Focus::Details && app.tab == DetailTab::Files => {
                "Enter  Expand or collapse"
            }
            _ if app.focus == Focus::Details && app.tab == DetailTab::Log => {
                "↑↓  Scroll    F5  Refresh"
            }
            "open" if area.width < 44 => "c  Close    t  Capture",
            "closed" if area.width < 48 => "o  Open    s  Switch",
            "open" => "c  Save and close    t  Capture template",
            "closed" => "o  Open    s  Switch    r  Rename    d  Remove",
            _ => "R  Recover interrupted operation",
        };
        Line::styled(clip(actions, area.width as usize), dim())
    } else {
        Line::default()
    };
    frame.render_widget(Paragraph::new(status), message);
    let hints: &[(&str, &str)] = if app.focus == Focus::Details {
        if app.selected_workspace().is_some() {
            &[
                ("Tab", "Tiles"),
                ("←→", "Tabs"),
                ("z", if app.zoom { "Restore" } else { "Zoom" }),
            ]
        } else {
            &[("Tab", "Tiles"), ("↑↓", "Scroll")]
        }
    } else {
        match app.page {
            Page::Workspaces => &[
                ("n", "New"),
                ("g", "Scaffold"),
                ("/", "Search"),
                ("Tab", "Details"),
            ],
            Page::Templates => &[
                ("a", "Import"),
                ("t", "Capture"),
                ("n", "Create"),
                ("/", "Search"),
            ],
            Page::Settings => &[("Enter", "Choose"), ("Tab", "Details")],
        }
    };
    let mut spans = Vec::new();
    let mut used = 0;
    let gap = if area.width >= 82 { "   " } else { "  " };
    for &(key, label) in hints
        .iter()
        .chain(&[("Ctrl+P", "Actions"), ("?", "Help"), ("q", "Quit")])
    {
        let size = key.chars().count() + label.len() + 1 + if used == 0 { 0 } else { gap.len() };
        if used + size > area.width as usize {
            continue;
        }
        if used != 0 {
            spans.push(Span::raw(gap));
        }
        spans.push(Span::styled(format!("{key} "), accent()));
        spans.push(Span::styled(label, dim()));
        used += size;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), tips);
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

fn palette(
    frame: &mut Frame,
    area: Rect,
    geometry: &mut Geometry,
    actions: &[Action],
    section: usize,
    query: &str,
    selected: usize,
) -> Rect {
    let width = area.width.min(64);
    let height = area.height.min(15);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let block = panel(Line::styled(" Actions ", primary()), true);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [categories, search, _, list, _, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(u16::from(height >= 10)),
        Constraint::Min(1),
        Constraint::Length(u16::from(height >= 10)),
        Constraint::Length(1),
    ])
    .areas(inner);
    let names = if width < 40 {
        ["Spaces", "Tpl", "Tools"]
    } else {
        ["Workspaces", "Templates", "Tools"]
    };
    let cols = Layout::horizontal([Constraint::Fill(1); 3]).split(categories);
    for (i, label) in names.into_iter().enumerate() {
        geometry.categories.push((i, cols[i]));
        frame.render_widget(
            Paragraph::new(Line::styled(
                label,
                tab_style(query.is_empty() && i == section),
            ))
            .centered(),
            cols[i],
        );
    }
    let text = if query.is_empty() {
        Line::styled("Type to search all actions", dim())
    } else {
        Line::from(vec![
            Span::styled("/ ", accent()),
            Span::raw(output::safe(query)),
            Span::styled("▏", accent()),
        ])
    };
    frame.render_widget(Paragraph::new(text), search);
    let start = (selected + 1).saturating_sub(list.height as usize);
    if actions.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled("No matching actions", dim())),
            list,
        );
    }
    for (i, action) in actions
        .iter()
        .enumerate()
        .skip(start)
        .take(list.height as usize)
    {
        let row = Rect::new(list.x, list.y + (i - start) as u16, list.width, 1);
        geometry.commands.push((*action, row));
        let chosen = i == selected;
        let [name, key] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(5)]).areas(row);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(if chosen { "› " } else { "  " }, accent()),
                Span::styled(
                    clip(action.label(), name.width.saturating_sub(2) as usize),
                    if chosen { accent() } else { Style::default() },
                ),
            ])),
            name,
        );
        frame.render_widget(
            Paragraph::new(Line::styled(
                action.shortcut(),
                if chosen { accent() } else { dim() },
            ))
            .right_aligned(),
            key,
        );
    }
    let text = if width >= 55 {
        "← →  Category    ↑ ↓  Move    Enter  Run    Esc  Back"
    } else {
        "←→ Group   ↑↓ Move   Enter Run"
    };
    frame.render_widget(Paragraph::new(Line::styled(text, dim())), footer);
    rect
}

fn help(frame: &mut Frame, area: Rect) -> Rect {
    modal(
        frame,
        area,
        "Keyboard shortcuts",
        vec![
            Line::styled("Navigation", primary()),
            property("1 / 2 / 3", "Workspaces / Templates / Settings"),
            property("Tab", "Focus navigation or details"),
            property("Arrows · j k", "Move across tiles · previous or next"),
            property("Enter", "Open group, focus details or submit form"),
            property("Backspace", "Return to the parent group"),
            property("b", "Switch saved templates and built-in starters"),
            property("[ / ] · z", "Switch tabs · zoom or restore details"),
            property("/ · Esc", "Search · clear search and selection"),
            property("f / v", "Filter state / toggle flat list"),
            property("Space", "Select workspaces or entire groups"),
            property("Ctrl+P", "Action palette"),
            Line::styled("Workspace actions", primary()),
            property("n / g", "Create / scaffold"),
            property("o / s / c", "Open / switch / close"),
            property("r / d", "Rename / remove"),
            property("a / t", "Import / capture template"),
            property("i / x / l", "Files / toggle excluded / Git log"),
            property("F5 / R", "Refresh / recover"),
            property("p / m / u", "Target / storage / environment"),
            Line::styled("Esc closes help · q exits", dim()),
        ],
        23,
    )
}
