use super::{Action, App, DetailTab, Dialog, Focus, NavRow, Page, RowKind};
use crate::{
    output,
    palette::{ACCENT, FAILURE, PRIMARY, Rgb, SUCCESS},
};
use benche::{FileChange, FileInfo, InstanceInfo, WorkspaceLog};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph, Wrap},
};

const GAP: u16 = 2;
const TILE_HEIGHT: u16 = 4;

#[derive(Default)]
pub(super) struct Geometry {
    pub pages: Vec<(Page, Rect)>,
    pub tabs: Vec<(DetailTab, Rect)>,
    pub nav: Rect,
    pub bands: Vec<std::ops::Range<usize>>,
    pub shortcuts: Vec<(KeyEvent, Rect)>,
    pub tiles: Vec<(usize, Rect)>,
    pub columns: usize,
    pub back: Rect,
    pub content: Rect,
    pub file_area: Rect,
    pub modal: Rect,
    pub help_limit: u16,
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
    let area = screen.inner(Margin {
        horizontal: if screen.width < 50 { 1 } else { GAP },
        vertical: u16::from(screen.height >= 27),
    });
    let [top, body, bottom] = Layout::vertical([
        Constraint::Length(if area.height >= 18 { 3 } else { 1 }),
        Constraint::Min(2),
        Constraint::Length(if area.height >= 18 {
            3
        } else if area.height >= 12 {
            2
        } else {
            1
        }),
    ])
    .areas(area);
    header(frame, top, app);
    let rows = app.rows();
    app.nav_selected = app.nav_selected.min(rows.len().saturating_sub(1));
    if app.focus == Focus::Details && !rows.is_empty() {
        details(frame, body, app, rows.get(app.nav_selected));
    } else {
        app.focus = Focus::Navigation;
        navigation(frame, body, app, &rows);
    }
    footer(frame, bottom, app);
    let area = screen;
    if let Some(dialog) = &app.dialog {
        frame.buffer_mut().set_style(area, dim());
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
            Dialog::Help(scroll) => help(frame, area, *scroll, &mut app.geometry),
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

fn row(area: Rect, y: u16) -> Rect {
    Rect::new(area.x, y, area.width, u16::from(y < area.bottom()))
}

fn rule(frame: &mut Frame, area: Rect) {
    frame.render_widget(
        Paragraph::new(Line::styled("─".repeat(area.width as usize), dim())),
        area,
    );
}

fn shortcut(key: &str) -> Option<KeyEvent> {
    let code = match key {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Space" => KeyCode::Char(' '),
        "Backspace" => KeyCode::Backspace,
        "Tab" => KeyCode::Tab,
        "F5" => KeyCode::F(5),
        "Ctrl+P" => return Some(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)),
        "←→" | "↑↓" | "←↑↓→" => return None,
        _ => KeyCode::Char(key.chars().next()?),
    };
    Some(KeyEvent::new(code, KeyModifiers::NONE))
}

// The same spans define the keyboard hints and their click targets.
fn controls(
    frame: &mut Frame,
    area: Rect,
    geometry: &mut Geometry,
    items: &[(&str, &str)],
    right: bool,
) {
    let gap = if area.width >= 72 { 3 } else { 2 };
    let mut width = 0;
    let mut labels = Vec::new();
    for &(key, label) in items {
        let line = Line::from(vec![
            Span::styled(key, accent()),
            Span::raw(" "),
            Span::styled(label, Style::default()),
        ]);
        let size = line.width() as u16;
        let next = width + size + if width > 0 { gap } else { 0 };
        if next <= area.width {
            labels.push((key, line, size));
            width = next;
        }
    }
    let mut x = if right { area.right() - width } else { area.x };
    for (key, line, size) in labels {
        let hit = Rect::new(x, area.y, size, area.height.min(1));
        if let Some(event) = shortcut(key) {
            geometry.shortcuts.push((event, hit));
        }
        frame.render_widget(Paragraph::new(line), hit);
        x += size + gap;
    }
}

fn header(frame: &mut Frame, area: Rect, app: &mut App) {
    let mut x = area.x;
    if area.width >= 50 {
        frame.render_widget(Paragraph::new(Line::styled("benche", primary())), area);
        x += 10;
    }
    let labels = if area.width < 40 {
        ["1 Work", "2 Tpl", "3 Set"]
    } else {
        ["1 Workspaces", "2 Templates", "3 Settings"]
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
        x = rect.right() + if area.width < 50 { 2 } else { 3 };
    }
    if area.right() > x {
        controls(
            frame,
            Rect::new(x, area.y, area.right() - x, 1),
            &mut app.geometry,
            &[("Ctrl+P", "Actions"), ("?", "Help")],
            true,
        );
    }
    if area.height > 1 {
        rule(frame, row(area, area.y + 1));
    }
}

fn toolbar(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.searching || !app.search.is_empty() {
        let cursor = if app.searching { "▏" } else { "" };
        let label = Line::from(vec![
            Span::styled("/ ", accent()),
            Span::raw(output::safe(&app.search)),
            Span::styled(cursor, accent()),
            Span::styled(
                if app.searching {
                    "   Enter to apply   Esc to clear"
                } else {
                    "   Esc to clear"
                },
                dim(),
            ),
        ]);
        frame.render_widget(Paragraph::new(label), area);
        return;
    }
    let scope = app.current_scope().map(|path| path.replace(':', " / "));
    let left = if let Some(scope) = scope {
        let size = (scope.chars().count() as u16 + 4).min(area.width.saturating_sub(10));
        app.geometry.back = Rect::new(area.x, area.y, size, 1);
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!("‹  {}", clip(&scope, size.saturating_sub(3) as usize)),
                accent(),
            )),
            app.geometry.back,
        );
        size
    } else {
        let title = match app.page {
            Page::Templates if app.builtins => "Built-in starters".into(),
            Page::Templates => "Saved templates".into(),
            Page::Settings => "Preferences and maintenance".into(),
            Page::Workspaces if app.snapshot.workspaces.is_empty() => "Start a project".into(),
            Page::Workspaces => {
                let open = app
                    .snapshot
                    .workspaces
                    .iter()
                    .filter(|info| info.state == "open")
                    .count();
                let total = app.snapshot.workspaces.len();
                if area.width < 44 {
                    format!("{total} total")
                } else {
                    format!("{total} total   ·   {open} open")
                }
            }
        };
        let size = (title.chars().count() as u16).min(area.width);
        frame.render_widget(
            Paragraph::new(Line::styled(title, primary())),
            Rect::new(area.x, area.y, size, 1),
        );
        size
    };
    let width = area.width.saturating_sub(left + 1);
    let tools = Rect::new(area.right() - width, area.y, width, 1);
    let filter = format!("Filter ({})", app.filter.label());
    let hints: &[(&str, &str)] = match app.page {
        Page::Workspaces => &[
            ("/", "Find"),
            (
                "f",
                if tools.width >= 36 {
                    &filter
                } else {
                    app.filter.label()
                },
            ),
            ("v", if app.flat { "Grouped" } else { "Flat" }),
        ],
        Page::Templates => &[
            ("b", if app.builtins { "Saved" } else { "Built-in" }),
            ("/", "Find"),
        ],
        Page::Settings => &[],
    };
    controls(frame, tools, &mut app.geometry, hints, true);
}

fn navigation(frame: &mut Frame, area: Rect, app: &mut App, rows: &[NavRow]) {
    let short = area.height < 13;
    let toolbar_height = if short { 1 } else { 2 };
    toolbar(frame, row(area, area.y), app);
    let y = area.y + toolbar_height;
    let available = area.bottom().saturating_sub(y);
    let columns = ((area.width + GAP) / 26).clamp(1, 6) as usize;
    app.geometry.columns = columns;
    let groups = rows.partition_point(|row| row.kind == RowKind::Group);
    let bands: Vec<_> = [0..groups, groups..rows.len()]
        .into_iter()
        .flat_map(|section| {
            let end = section.end;
            section
                .step_by(columns)
                .map(move |i| i..(i + columns).min(end))
        })
        .collect();
    if bands.is_empty() {
        let msg = if app.page == Page::Templates && !app.builtins && app.search.is_empty() {
            "No saved templates yet. Import a directory with a or capture an open workspace with t."
        } else {
            "No matching entries. Clear the search or change the filter."
        };
        frame.render_widget(
            Paragraph::new(Line::styled(msg, dim())).wrap(Wrap { trim: true }),
            Rect::new(area.x, y, area.width, available),
        );
        return;
    }
    let selected = bands
        .iter()
        .position(|band| band.contains(&app.nav_selected))
        .unwrap_or(0);
    // Folder rows are compact. Leave enough room below the board for a preview.
    let preview = if available >= 13 { 7 } else { 0 };
    let budget = available.saturating_sub(preview);
    let compact = budget < 5;
    let cost = |i: usize, first: usize| -> u16 {
        let folder = bands[i].start < groups;
        let heading = !compact && (i == first || bands[i].start == groups);
        let tile = if compact || folder { 1 } else { TILE_HEIGHT };
        tile + u16::from(heading) + u16::from(i > first)
    };
    let fits = |first: usize, last: usize| {
        (first..=last)
            .map(|i| cost(i, first) as usize)
            .sum::<usize>()
            <= budget as usize
    };
    let mut first = app
        .nav_scroll
        .min(selected)
        .max(selected.saturating_sub(budget as usize));
    while first < selected && !fits(first, selected) {
        first += 1;
    }
    let mut last = selected;
    while last + 1 < bands.len() && fits(first, last + 1) {
        last += 1;
    }
    while first > 0 && fits(first - 1, last) {
        first -= 1;
    }
    app.nav_scroll = first;
    let widths = Layout::horizontal(vec![Constraint::Fill(1); columns])
        .spacing(GAP)
        .split(area);
    let mut top = y;
    for (i, band) in bands.iter().enumerate().take(last + 1).skip(first) {
        let folders = band.start < groups;
        if i > first {
            top += 1;
        }
        if !compact && (i == first || band.start == groups) {
            let (title, count) = if folders {
                ("Groups", groups)
            } else {
                (
                    match rows[band.start].kind {
                        RowKind::Workspace => "Workspaces",
                        RowKind::Template => "Revisions",
                        RowKind::Builtin => "Languages",
                        RowKind::Setting => "Settings",
                        _ => "Quick start",
                    },
                    rows.len() - groups,
                )
            };
            let line = row(area, top);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(title, primary()),
                    Span::styled(format!("  {count}"), dim()),
                ])),
                line,
            );
            if i == first && (first > 0 || last + 1 < bands.len()) && area.width >= 36 {
                let pos = format!(
                    "{}–{} of {}",
                    bands[first].start + 1,
                    bands[last].end,
                    rows.len()
                );
                frame.render_widget(
                    Paragraph::new(Line::styled(pos, dim())).right_aligned(),
                    line,
                );
            }
            top += 1;
        }
        let height = if folders || compact { 1 } else { TILE_HEIGHT };
        for (column, index) in band.clone().enumerate() {
            let slot = widths[column];
            let rect = Rect::new(slot.x, top, slot.width, height);
            app.geometry.tiles.push((index, rect));
            let item = &rows[index];
            let selected = index == app.nav_selected;
            if folders || compact {
                let marker = if item.marked {
                    "✓ "
                } else if selected {
                    "› "
                } else {
                    "  "
                };
                let suffix = if folders {
                    let group = item.key.trim_end_matches('/');
                    let n = if app.page == Page::Templates {
                        app.template_members(group).len()
                    } else {
                        app.group_names(group).len()
                    };
                    format!("  {n}")
                } else {
                    String::new()
                };
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(marker, accent()),
                        Span::styled(if folders { "▸ " } else { "" }, dim()),
                        Span::styled(
                            clip(
                                &item.label,
                                (rect.width as usize).saturating_sub(4 + suffix.len()),
                            ),
                            if selected {
                                accent().add_modifier(Modifier::UNDERLINED)
                            } else {
                                primary()
                            },
                        ),
                        Span::styled(suffix, dim()),
                    ])),
                    rect,
                );
            } else {
                tile(frame, rect, item, app, selected);
            }
        }
        top += height;
    }
    app.geometry.bands = bands;
    app.geometry.nav = Rect::new(area.x, y, area.width, top - y);
    if area.bottom().saturating_sub(top) >= 6 {
        let detail = Rect::new(area.x, top + 1, area.width, area.bottom() - top - 1);
        details(frame, detail, app, rows.get(app.nav_selected));
    }
}

fn tile(frame: &mut Frame, area: Rect, row: &NavRow, app: &App, selected: bool) {
    let focused = selected && app.focus == Focus::Navigation;
    let block = panel("", focused);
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
            } else if let Some(spec) = app
                .workspace(&row.key)
                .and_then(|info| info.scaffold.as_ref())
            {
                spec.language.label().to_owned()
            } else {
                output::size(row.bytes)
            };
            Line::from(vec![
                Span::styled(format!("  {state}"), rgb.map_or_else(dim, color)),
                Span::styled(format!("  ·  {suffix}"), dim()),
            ])
        }
        RowKind::Group => unreachable!("groups use compact rows"),
        RowKind::Builtin if row.key == "empty" => Line::styled("  No starter files", dim()),
        RowKind::Builtin => {
            let frameworks = benche::Language::from_name(&row.key)
                .map(|lang| benche::ScaffoldSpec::new(lang).frameworks().len())
                .unwrap_or(1);
            Line::styled(format!("  Vanilla + {} more", frameworks - 1), dim())
        }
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
    let [heading, separator, content] = Layout::vertical([
        Constraint::Length(if area.width < 52 && row.kind == RowKind::Workspace {
            2
        } else {
            1
        }),
        Constraint::Length(if area.height >= 10 {
            2
        } else if area.height >= 5 {
            1
        } else {
            0
        }),
        Constraint::Min(0),
    ])
    .areas(area);
    if !separator.is_empty() {
        rule(frame, separator);
    }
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
        let with_keys = heading.width >= 58;
        let width = 13
            + DetailTab::Log.name(has_git).len() as u16
            + 2 * gap
            + if with_keys { 4 } else { 0 };
        let mut x = if heading.height == 2 {
            heading.x
        } else {
            heading.right().saturating_sub(width)
        };
        if heading.height == 1 {
            name_area.width = x.saturating_sub(heading.x + 2);
        }
        for tab in DetailTab::ALL {
            let key = match tab {
                DetailTab::Files if with_keys => "i ",
                DetailTab::Log if with_keys => "l ",
                _ => "",
            };
            let rect = Rect::new(
                x,
                heading.bottom() - 1,
                (tab.name(has_git).len() + key.len()) as u16,
                1,
            );
            app.geometry.tabs.push((tab, rect));
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(key, accent()),
                    Span::styled(tab.name(has_git), tab_style(app.tab == tab)),
                ])),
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
        app.geometry
            .shortcuts
            .push((KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), name_area));
        "‹  "
    } else {
        app.geometry
            .shortcuts
            .push((KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), name_area));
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
    if app.focus == Focus::Navigation {
        let location = output::location(info.path.as_ref().unwrap_or(&app.target));
        let template = if info.adopted_baseline {
            "-"
        } else {
            &info.template
        };
        let mut lines = vec![
            property(
                if info.path.is_some() {
                    "Location"
                } else {
                    "Open target"
                },
                &location,
            ),
            property("Template", template),
            property(
                "Storage",
                &format!(
                    "{} saved   ·   {} delta",
                    output::size(info.logical_size),
                    output::size(info.stored_size)
                ),
            ),
        ];
        if let Some(spec) = &info.scaffold {
            lines.push(property(
                "Project",
                &format!("{}   ·   {}", spec.language.label(), spec.framework),
            ));
        }
        paragraph(frame, area, lines, 0);
        return;
    }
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
    if area.width >= 74 && area.height >= 6 {
        let [left, right] = Layout::horizontal([Constraint::Percentage(55), Constraint::Fill(1)])
            .spacing(GAP)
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
        app.geometry.shortcuts.push((
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            Rect::new(legend.x + 18, legend.y, 8, legend.height),
        ));
        hints.push(Span::styled("    x ", accent()));
        hints.push(Span::styled(
            if app.hide_excluded { "Show" } else { "Hide" },
            dim(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(hints)), legend);
    if total > 0 && legend.width >= 43 {
        let progress = format!("{} / {total}", selected + 1);
        frame.render_widget(
            Paragraph::new(Line::styled(progress, dim())).right_aligned(),
            legend,
        );
    }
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
    if row.kind == RowKind::Builtin && row.key == "empty" {
        lines.push(Line::styled(
            "Start with an empty directory and no language tools.",
            dim(),
        ));
    } else if row.kind == RowKind::Builtin {
        if let Some(language) = benche::Language::from_name(&row.key) {
            let spec = benche::ScaffoldSpec::new(language);
            lines.push(property("Default", "vanilla"));
            lines.push(property("Frameworks", &spec.frameworks()[1..].join(", ")));
            if !spec.build_tools().is_empty() {
                lines.push(property("Build tools", &spec.build_tools().join(", ")));
            }
            if language == benche::Language::Js {
                lines.push(property("Runtimes", "node, bun, deno"));
            }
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

fn footer(frame: &mut Frame, area: Rect, app: &mut App) {
    let last = area.bottom() - 1;
    if area.height >= 3 {
        rule(frame, row(area, area.y));
    }
    let marks = match app.page {
        Page::Workspaces => app.marked.len(),
        Page::Templates => app.marked_templates.len(),
        _ => 0,
    };
    let status = if let Some((_, label)) = &app.worker {
        let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][app.tick % 10];
        Some(Line::styled(format!("{spinner} {label}…"), accent()))
    } else if app.failure {
        Some(Line::styled(output::safe(&app.status), color(FAILURE)))
    } else if marks > 0 {
        Some(Line::styled(
            format!("{marks} selected    Esc clears selection"),
            accent(),
        ))
    } else if app.status != "Ready" {
        Some(Line::styled(output::safe(&app.status), color(SUCCESS)))
    } else {
        None
    };
    let selected = app.selected_row();
    let detail = app.focus == Focus::Details;
    let workspace = selected
        .as_ref()
        .is_some_and(|r| r.kind == RowKind::Workspace);
    let files = detail && workspace && app.tab == DetailTab::Files;
    let log = detail && workspace && app.tab == DetailTab::Log;
    if area.height >= 2 {
        let upper = row(area, last - 1);
        if let Some(message) = status {
            frame.render_widget(Paragraph::new(message), upper);
        } else {
            let actions: &[(&str, &str)] = if app.searching {
                &[("Enter", "Apply"), ("Esc", "Clear")]
            } else if files {
                &[
                    ("Enter", "Toggle folder"),
                    ("Backspace", "Parent"),
                    ("F5", "Refresh"),
                ]
            } else if log {
                &[("↑↓", "Scroll"), ("F5", "Refresh")]
            } else {
                match selected.as_ref().map(|row| row.kind) {
                    Some(RowKind::Workspace) => match selected.as_ref().unwrap().state.as_str() {
                        "open" => &[
                            ("c", "Save & close"),
                            ("t", "Capture template"),
                            ("r", "Rename"),
                        ],
                        "closed" => &[
                            ("o", "Open"),
                            ("s", "Switch"),
                            ("r", "Rename"),
                            ("d", "Remove"),
                        ],
                        _ => &[("R", "Recover")],
                    },
                    Some(RowKind::Group) => &[("Enter", "Browse group"), ("Space", "Select group")],
                    Some(RowKind::Template) => &[
                        ("n", "Use template"),
                        ("a", "Import"),
                        ("t", "Capture"),
                        ("d", "Remove"),
                    ],
                    Some(RowKind::Builtin)
                        if selected.as_ref().is_some_and(|row| row.key == "empty") =>
                    {
                        &[("n", "Create workspace")]
                    }
                    Some(RowKind::Builtin) => &[("n", "Use defaults"), ("g", "Configure")],
                    Some(RowKind::Setting) => &[("Enter", "Choose setting")],
                    _ if app.page == Page::Templates => {
                        &[("a", "Import"), ("t", "Capture"), ("b", "Built-in")]
                    }
                    _ => &[("n", "New"), ("g", "Scaffold"), ("a", "Import")],
                }
            };
            controls(frame, upper, &mut app.geometry, actions, false);
        }
    }
    let mut hints = Vec::new();
    if detail {
        hints.push(("Esc", "Back"));
        if workspace {
            hints.push(("←→", "Tabs"));
        }
        if !files && !log {
            hints.push(("↑↓", "Scroll"));
        }
    } else if !app.searching {
        if app.current_scope().is_some() && app.search.is_empty() {
            hints.push(("Backspace", "Up"));
        }
        if workspace
            || matches!(
                selected.as_ref().map(|r| r.kind),
                Some(RowKind::Template | RowKind::Builtin)
            )
        {
            hints.push(("Enter", "Inspect"));
        }
        if app.page == Page::Workspaces && !app.snapshot.workspaces.is_empty() {
            hints.extend([("n", "New"), ("g", "Scaffold")]);
        }
        if workspace
            || selected
                .as_ref()
                .is_some_and(|r| r.kind == RowKind::Template)
        {
            hints.push(("Space", "Select"));
        }
        if area.width >= 50 {
            hints.push(("←↑↓→", "Move"));
        }
    }
    if app.searching {
        return;
    }
    let shown = |key| {
        app.geometry
            .shortcuts
            .iter()
            .any(|(event, _)| Some(*event) == shortcut(key))
    };
    let mut common = Vec::new();
    if !shown("Ctrl+P") {
        common.push(("Ctrl+P", "Actions"));
    }
    if !shown("?") {
        common.push(("?", "Help"));
    }
    common.push(("q", "Quit"));
    if area.width < 72 {
        let at = hints.len().min(1);
        hints.splice(at..at, common);
    } else {
        hints.extend(common);
    }
    controls(frame, row(area, last), &mut app.geometry, &hints, false);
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
    let height = area.height.min(8 + actions.len().clamp(3, 8) as u16);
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
    let [categories, _, search, _, list, _, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::from(height >= 10)),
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

fn help(frame: &mut Frame, area: Rect, scroll: u16, geometry: &mut Geometry) -> Rect {
    let width = area.width.min(70);
    let height = area.height.min(29);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let block = panel(Line::styled(" Shortcuts ", primary()), true);
    let [body, footer] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(block.inner(rect));
    frame.render_widget(block, rect);
    let lines = vec![
        Line::styled("Browse", primary()),
        property("1 / 2 / 3", "Workspaces / Templates / Settings"),
        property("Arrows · j k", "Move by row or column · next or previous"),
        property("Enter", "Open a group, inspect a tile or submit a form"),
        property("Esc", "Return, cancel or clear selection"),
        property("Backspace", "Parent group or folder"),
        property("Space", "Select a tile or an entire group"),
        property("/ · f · v", "Search · filter by state · toggle flat view"),
        property("Ctrl+P", "Actions by category, type to search all"),
        Line::default(),
        Line::styled("Inspect", primary()),
        property("← → or [ ]", "Previous or next tab"),
        property("i · l", "Files · Git log or Spacelog"),
        property("Enter · x", "Toggle a folder · hide or show excluded"),
        property("Tab or z", "Toggle full inspection"),
        Line::default(),
        Line::styled("Manage", primary()),
        property("n / g", "Create / scaffold"),
        property("o / s / c", "Open / switch / save and close"),
        property("r / d", "Rename / remove"),
        property("a / t / b", "Import / capture / switch template library"),
        property("p / m / u", "Target / storage / prepare environment"),
        property("F5 / R", "Refresh / recover"),
        property("q", "Quit Benche"),
    ];
    let list = Paragraph::new(lines).wrap(Wrap { trim: true });
    geometry.help_limit = list
        .line_count(body.width)
        .saturating_sub(body.height as usize) as u16;
    frame.render_widget(list.scroll((scroll.min(geometry.help_limit), 0)), body);
    frame.render_widget(
        Paragraph::new(Line::styled(
            if geometry.help_limit > 0 {
                "↑↓ Scroll   Esc Back"
            } else {
                "Esc Back"
            },
            accent(),
        )),
        footer,
    );
    rect
}
