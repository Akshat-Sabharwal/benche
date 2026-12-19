use crate::{
    output::{self, FileTree, FileViewOptions, InspectView},
    palette::{ACCENT, FAILURE, PRIMARY, Rgb, SUCCESS},
};
use anyhow::Result;
use crossterm::{
    cursor,
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        MouseButton, MouseEventKind,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode},
};
use devspace::{FileInfo, WorkspaceDetails};
use ratatui::{
    Frame, Terminal, TerminalOptions, Viewport,
    backend::CrosstermBackend,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
};
use std::{
    collections::HashSet,
    io::{self, Write},
};

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableMouseCapture, cursor::Show);
        let _ = disable_raw_mode();
    }
}

fn accent(color: Rgb, bold: bool) -> Style {
    let style = if output::styled() {
        Style::default().fg(color.tui())
    } else {
        Style::default()
    };
    if bold {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    }
}
fn muted() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

fn panel(title: &str) -> Block<'_> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(muted())
        .title(Line::styled(format!(" {title} "), accent(PRIMARY, true)))
}

fn property(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label}  "), muted()),
        Span::raw(output::safe(value)),
    ])
}

fn overview(details: &WorkspaceDetails) -> Vec<Line<'static>> {
    let info = &details.info;
    let mut lines = vec![
        property(
            "Template",
            if info.adopted_baseline {
                "Adopted baseline"
            } else {
                &info.template
            },
        ),
        property(
            "Storage",
            &format!(
                "{} logical · {} delta",
                output::size(info.logical_size),
                output::size(info.stored_size)
            ),
        ),
    ];
    if let Some(path) = &info.path {
        lines.push(property("Location", &path.display().to_string()));
    }
    if let Some(description) = &details.description {
        lines.push(property("Description", description));
    }
    lines
}

fn config(details: &WorkspaceDetails) -> Vec<Line<'static>> {
    let info = &details.info;
    vec![
        property(
            "Package manager",
            info.package_manager.as_deref().unwrap_or("-"),
        ),
        property(
            "Inclusions",
            &if info.inclusions.is_empty() {
                "All files".into()
            } else {
                info.inclusions.join(", ")
            },
        ),
        property(
            "Exclusions",
            &if info.exclusions.is_empty() {
                "-".into()
            } else {
                info.exclusions.join(", ")
            },
        ),
    ]
}

fn services(details: &WorkspaceDetails) -> Vec<Line<'static>> {
    let infra = &details.infrastructure;
    let Some(file) = &infra.compose_file else {
        return vec![Line::styled(" No services declared", muted())];
    };
    let mut lines = vec![Line::styled(
        format!(" {} · declared", output::safe(file)),
        muted(),
    )];
    if let Some(error) = &infra.error {
        lines.push(Line::styled(output::safe(error), accent(FAILURE, false)));
        return lines;
    }
    for service in &infra.services {
        let definition = service
            .image
            .clone()
            .or_else(|| service.build.as_ref().map(|path| format!("build {path}")))
            .unwrap_or_default();
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {}  ", output::safe(&service.name)),
                accent(ACCENT, true),
            ),
            Span::raw(output::safe(&definition)),
            Span::styled(
                format!("  {}", output::safe(&service.ports.join(", "))),
                muted(),
            ),
        ]));
    }
    lines
}

fn history(details: &WorkspaceDetails) -> Vec<Line<'static>> {
    if details.history.is_empty() {
        return vec![Line::styled(" No history recorded", muted())];
    }
    details
        .history
        .iter()
        .rev()
        .take(3)
        .map(|event| {
            let time = chrono::DateTime::<chrono::Utc>::from_timestamp(event.timestamp as i64, 0)
                .map_or_else(
                    || event.timestamp.to_string(),
                    |time| time.format("%m-%d %H:%M").to_string(),
                );
            Line::from(vec![
                Span::styled(format!(" {time}  "), muted()),
                Span::styled(output::safe(&event.event), accent(PRIMARY, true)),
            ])
        })
        .collect()
}

fn draw_panel(frame: &mut Frame, area: Rect, title: &str, lines: Vec<Line<'static>>) {
    if area.height > 0 && area.width > 0 {
        frame.render_widget(
            Paragraph::new(lines)
                .block(panel(title))
                .wrap(Wrap { trim: false }),
            area,
        );
    }
}

fn summary_grid(frame: &mut Frame, area: Rect, details: &WorkspaceDetails) -> Rect {
    if area.width >= 84 && area.height >= 12 {
        let rows = Layout::vertical([Constraint::Length(6), Constraint::Min(3)]).split(area);
        let top = Layout::horizontal([Constraint::Percentage(53), Constraint::Percentage(47)])
            .split(rows[0]);
        draw_panel(frame, top[0], "Overview", overview(details));
        draw_panel(frame, top[1], "Config", config(details));
        let lower = Layout::horizontal([Constraint::Percentage(53), Constraint::Percentage(47)])
            .split(rows[1]);
        let right = Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(lower[1]);
        draw_panel(frame, right[0], "Services", services(details));
        draw_panel(frame, right[1], "History", history(details));
        lower[0]
    } else if area.height >= 14 {
        let rows = Layout::vertical([
            Constraint::Length(5),
            Constraint::Length(5),
            Constraint::Min(3),
        ])
        .split(area);
        let top = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(rows[0]);
        let middle = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(rows[1]);
        draw_panel(frame, top[0], "Overview", overview(details));
        draw_panel(frame, top[1], "Config", config(details));
        draw_panel(frame, middle[0], "Services", services(details));
        draw_panel(frame, middle[1], "History", history(details));
        rows[2]
    } else if area.width >= 58 && area.height >= 6 {
        // Short split terminals still have room for the tree and a concise
        // overview. Focused views expose the rest of each section.
        let columns = Layout::horizontal([Constraint::Percentage(53), Constraint::Percentage(47)])
            .split(area);
        let info = &details.info;
        let services = details
            .infrastructure
            .services
            .iter()
            .map(|service| service.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let latest = details
            .history
            .last()
            .map_or("-", |event| event.event.as_str());
        draw_panel(
            frame,
            columns[1],
            "Overview",
            vec![
                property(
                    "Template",
                    if info.adopted_baseline {
                        "Adopted baseline"
                    } else {
                        &info.template
                    },
                ),
                property(
                    "Storage",
                    &format!(
                        "{} logical · {} delta",
                        output::size(info.logical_size),
                        output::size(info.stored_size)
                    ),
                ),
                property("Config", info.package_manager.as_deref().unwrap_or("-")),
                property(
                    "Services",
                    if services.is_empty() { "-" } else { &services },
                ),
                property("History", latest),
            ],
        );
        columns[0]
    } else {
        area
    }
}

struct Row<'a> {
    file: &'a FileInfo,
    prefix: String,
    last: bool,
}

fn rows<'a>(
    tree: &FileTree<'a>,
    nodes: &[&'a FileInfo],
    expanded: &HashSet<&'a str>,
    prefix: &str,
    out: &mut Vec<Row<'a>>,
) {
    for (index, &file) in nodes.iter().enumerate() {
        let last = index + 1 == nodes.len();
        out.push(Row {
            file,
            prefix: prefix.into(),
            last,
        });
        if expanded.contains(file.path.as_str()) {
            let child_prefix = format!("{prefix}{}", if last { "    " } else { "│   " });
            rows(
                tree,
                tree.children(&file.path),
                expanded,
                &child_prefix,
                out,
            );
        }
    }
}

fn row_line(
    row: &Row<'_>,
    tree: &FileTree<'_>,
    expanded: &HashSet<&str>,
    selected: bool,
) -> Line<'static> {
    let file = row.file;
    let (symbol, color) = match file.state.as_str() {
        "added" => ("+", Some(SUCCESS)),
        "modified" => ("~", Some(ACCENT)),
        "deleted" => ("-", Some(FAILURE)),
        "excluded" => ("×", None),
        _ => ("·", None),
    };
    let branch = !tree.children(&file.path).is_empty();
    let arrow = if branch {
        if expanded.contains(file.path.as_str()) {
            "▾ "
        } else {
            "▸ "
        }
    } else {
        "  "
    };
    let connector = if row.last { "└──" } else { "├──" };
    let name = format!(
        "{}{}",
        output::safe(file.path.rsplit('/').next().unwrap_or(&file.path)),
        if file.kind == "directory" { "/" } else { "" }
    );
    let name_style = if file.state == "excluded" {
        muted()
    } else if file.kind == "directory" {
        accent(ACCENT, false)
    } else {
        Style::default()
    };
    let marker_style = color.map_or_else(muted, |color| accent(color, false));
    let mut spans = vec![
        Span::styled(
            format!(
                "{}{}{connector} ",
                if selected { "› " } else { "  " },
                row.prefix
            ),
            muted(),
        ),
        Span::styled(format!("{symbol} "), marker_style),
        Span::styled(arrow, accent(PRIMARY, false)),
        Span::styled(name, name_style),
    ];
    if file.state == "excluded" {
        spans.push(Span::styled("  excluded", muted()));
    }
    if let Some(target) = &file.target {
        spans.push(Span::styled(
            format!(" → {}", output::safe(target)),
            muted(),
        ));
    }
    if selected {
        let style = if output::styled() {
            Style::default()
                .bg(PRIMARY.tui())
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::REVERSED)
        };
        for span in &mut spans {
            span.style = style;
        }
        Line::from(spans).style(style)
    } else {
        Line::from(spans)
    }
}

pub fn run(details: &WorkspaceDetails, view: InspectView, options: &FileViewOptions) -> Result<()> {
    let (width, height) = crossterm::terminal::size()?;
    if width < 25 || height < 6 {
        output::inspect(details, view, options);
        return Ok(());
    }
    let tree = FileTree::new(&details.files);
    let root = options.branch.as_deref().unwrap_or("");
    let roots: Vec<&FileInfo> = if root.is_empty() {
        tree.children("").to_vec()
    } else {
        details
            .files
            .iter()
            .filter(|file| file.path == root)
            .collect()
    };
    let depth = options.depth.unwrap_or(2);
    let mut expanded = HashSet::new();
    for file in &details.files {
        let relative = if root.is_empty() {
            file.path.as_str()
        } else {
            file.path
                .strip_prefix(root)
                .unwrap_or(&file.path)
                .trim_start_matches('/')
        };
        let level = if relative.is_empty() {
            0
        } else {
            relative.split('/').count()
        };
        if !tree.children(&file.path).is_empty()
            && (depth == 0 || level < depth)
            && (file.state != "excluded" || options.depth.is_some() || options.branch.is_some())
        {
            expanded.insert(file.path.as_str());
        }
    }
    enable_raw_mode()?;
    let _restore = Restore;
    execute!(io::stdout(), EnableMouseCapture, cursor::Hide)?;
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Inline(height.saturating_sub(2).min(24)),
        },
    )?;
    let mut selected = 0usize;
    let mut scroll = 0usize;
    let mut hit = Rect::default();
    let mut last_area = Rect::default();
    loop {
        let mut visible = Vec::new();
        rows(&tree, &roots, &expanded, "", &mut visible);
        selected = selected.min(visible.len().saturating_sub(1));
        terminal.draw(|frame| {
            let area = frame.area();
            last_area = area;
            let layout = Layout::vertical([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
            ])
            .split(area);
            let (status, color) = output::status_name(&details.info.state);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(format!(" {}  ", details.info.name), accent(PRIMARY, true)),
                    Span::styled(
                        status,
                        color.map_or_else(muted, |color| accent(color, true)),
                    ),
                ])),
                layout[0],
            );
            let tree_area = if matches!(view, InspectView::Summary) {
                summary_grid(frame, layout[1], details)
            } else {
                layout[1]
            };
            let block = panel("Files");
            hit = block.inner(tree_area);
            let capacity = usize::from(hit.height);
            if selected < scroll {
                scroll = selected;
            }
            if capacity > 0 && selected >= scroll + capacity {
                scroll = selected + 1 - capacity;
            }
            scroll = scroll.min(visible.len().saturating_sub(capacity.max(1)));
            let lines: Vec<Line> = visible
                .iter()
                .enumerate()
                .skip(scroll)
                .take(capacity)
                .map(|(i, row)| row_line(row, &tree, &expanded, i == selected))
                .collect();
            frame.render_widget(
                Paragraph::new(if lines.is_empty() {
                    vec![Line::styled(" Empty file tree", muted())]
                } else {
                    lines
                })
                .block(block),
                tree_area,
            );
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(" ↑↓ ", accent(ACCENT, true)),
                    Span::raw("navigate  "),
                    Span::styled("Enter / click ", accent(ACCENT, true)),
                    Span::raw("expand  "),
                    Span::styled("q/Esc ", accent(ACCENT, true)),
                    Span::raw("exit"),
                ])),
                layout[2],
            );
        })?;
        let selected_path = visible.get(selected).map(|row| row.file.path.as_str());
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Char('q') | KeyCode::Esc => break,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                KeyCode::Up => selected = selected.saturating_sub(1),
                KeyCode::Down => selected = (selected + 1).min(visible.len().saturating_sub(1)),
                KeyCode::Home => selected = 0,
                KeyCode::End => selected = visible.len().saturating_sub(1),
                KeyCode::PageUp => {
                    selected = selected.saturating_sub(usize::from(hit.height).max(1))
                }
                KeyCode::PageDown => {
                    selected = (selected + usize::from(hit.height).max(1))
                        .min(visible.len().saturating_sub(1))
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some(path) = selected_path
                        && !tree.children(path).is_empty()
                        && !expanded.remove(path)
                    {
                        expanded.insert(path);
                    }
                }
                KeyCode::Right => {
                    if let Some(path) = selected_path
                        && !tree.children(path).is_empty()
                        && !expanded.insert(path)
                    {
                        selected = (selected + 1).min(visible.len().saturating_sub(1));
                    }
                }
                KeyCode::Left => {
                    if let Some(path) = selected_path
                        && !expanded.remove(path)
                        && let Some((parent, _)) = path.rsplit_once('/')
                        && let Some(index) = visible.iter().position(|row| row.file.path == parent)
                    {
                        selected = index;
                    }
                }
                _ => {}
            },
            Event::Mouse(mouse)
                if mouse.column >= hit.x
                    && mouse.column < hit.right()
                    && mouse.row >= hit.y
                    && mouse.row < hit.bottom() =>
            {
                match mouse.kind {
                    MouseEventKind::ScrollUp => selected = selected.saturating_sub(3),
                    MouseEventKind::ScrollDown => {
                        selected = (selected + 3).min(visible.len().saturating_sub(1))
                    }
                    MouseEventKind::Down(MouseButton::Left) => {
                        let index = scroll + usize::from(mouse.row - hit.y);
                        if let Some(row) = visible.get(index) {
                            selected = index;
                            let path = row.file.path.as_str();
                            if !tree.children(path).is_empty() && !expanded.remove(path) {
                                expanded.insert(path);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let screen_height = terminal.size()?.height;
    let row = last_area.bottom().min(screen_height.saturating_sub(1));
    execute!(terminal.backend_mut(), cursor::MoveTo(0, row), cursor::Show)?;
    if last_area.bottom() >= screen_height {
        write!(terminal.backend_mut(), "\r\n")?;
    }
    terminal.backend_mut().flush()?;
    Ok(())
}
