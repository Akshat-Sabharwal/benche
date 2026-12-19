use crate::{
    inline_terminal, output,
    palette::{ACCENT, PRIMARY, Rgb},
    workspace_tree::{WorkspaceRow, WorkspaceTree},
};
use anyhow::Result;
use crossterm::event::{
    self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table},
};
use std::collections::HashSet;

fn accent(color: Rgb) -> Style {
    if output::styled() {
        Style::default().fg(color.tui())
    } else {
        Style::default()
    }
}
fn muted() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

fn status(row: &WorkspaceRow<'_, '_>) -> (String, Style) {
    if let Some(info) = row.node.workspace {
        let (label, color) = output::status_name(&info.state);
        (
            if info.incognito {
                format!("{label} · temp")
            } else {
                label.into()
            },
            color.map_or_else(muted, accent),
        )
    } else {
        ("Namespace".into(), muted())
    }
}

fn table_row(row: &WorkspaceRow<'_, '_>, expanded: &HashSet<&str>, selected: bool) -> Row<'static> {
    let arrow = if row.node.children.is_empty() {
        "  "
    } else if expanded.contains(row.node.name.as_str()) {
        "▾ "
    } else {
        "▸ "
    };
    let name = Line::from(vec![
        Span::styled(
            if selected { "› " } else { "  " },
            accent(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::raw("  ".repeat(row.depth)),
        Span::styled(arrow, accent(ACCENT)),
        Span::styled(
            row.node.label.clone(),
            if row.node.children.is_empty() {
                Style::default()
            } else {
                Style::default().add_modifier(Modifier::BOLD)
            },
        ),
    ]);
    let (status, status_style) = status(row);
    let (template, delta, location) = row.node.workspace.map_or_else(
        || ("-".into(), "-".into(), "-".into()),
        |info| {
            (
                if info.adopted_baseline {
                    "-".into()
                } else {
                    info.template.clone()
                },
                output::size(info.stored_size),
                info.path
                    .as_ref()
                    .map_or("-".into(), |path| output::safe(&path.display().to_string())),
            )
        },
    );
    Row::new([
        Cell::from(name),
        Cell::from(status).style(status_style),
        Cell::from(template),
        Cell::from(delta),
        Cell::from(location),
    ])
}

fn column_spacing(width: u16) -> u16 {
    if width >= 100 {
        7
    } else if width >= 75 {
        5
    } else {
        3
    }
}

fn widths(rows: &[WorkspaceRow<'_, '_>], width: u16, spacing: u16) -> [Constraint; 5] {
    let content_width = usize::from(width.saturating_sub(spacing * 4));
    let name = rows
        .iter()
        .map(|row| 4 + row.depth * 2 + row.node.label.len())
        .max()
        .unwrap_or(9)
        .max(10);
    let status_width = rows
        .iter()
        .map(|row| status(row).0.len())
        .max()
        .unwrap_or(6)
        .max(6);
    let template = rows
        .iter()
        .filter_map(|row| row.node.workspace)
        .map(|info| info.template.len())
        .max()
        .unwrap_or(8)
        .max(8);
    let delta = rows
        .iter()
        .filter_map(|row| row.node.workspace)
        .map(|info| output::size(info.stored_size).len())
        .max()
        .unwrap_or(5)
        .max(5);
    [
        Constraint::Length(name.min((content_width * 30 / 100).max(10)) as u16),
        Constraint::Length(status_width.min((content_width / 5).clamp(6, 18)) as u16),
        Constraint::Length(template.min((content_width * 22 / 100).max(8)) as u16),
        Constraint::Length(delta.min((content_width * 13 / 100).clamp(5, 12)) as u16),
        Constraint::Fill(1),
    ]
}

pub(crate) fn run(tree: &WorkspaceTree<'_>, expand_all: bool) -> Result<()> {
    let (_, screen_height) = crossterm::terminal::size()?;
    let all_rows = tree.rows(None);
    let height = (all_rows.len().saturating_add(2).min(24) as u16)
        .min(screen_height.saturating_sub(2))
        .max(3);
    let mut expanded: HashSet<&str> = if expand_all {
        all_rows
            .iter()
            .filter(|row| !row.node.children.is_empty())
            .map(|row| row.node.name.as_str())
            .collect()
    } else {
        HashSet::new()
    };
    inline_terminal::run(height, |terminal| {
        let mut selected = 0usize;
        let mut scroll = 0usize;
        let mut hit = Rect::default();
        loop {
            let visible = tree.rows(Some(&expanded));
            selected = selected.min(visible.len().saturating_sub(1));
            terminal.draw(|frame| {
                let area = frame.area();
                let layout =
                    Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
                let table_area = layout[0];
                hit = Rect::new(
                    table_area.x,
                    table_area.y.saturating_add(1),
                    table_area.width,
                    table_area.height.saturating_sub(1),
                );
                let capacity = usize::from(hit.height);
                if selected < scroll {
                    scroll = selected;
                }
                if capacity > 0 && selected >= scroll + capacity {
                    scroll = selected + 1 - capacity;
                }
                scroll = scroll.min(visible.len().saturating_sub(capacity.max(1)));
                let rendered = visible
                    .iter()
                    .enumerate()
                    .skip(scroll)
                    .take(capacity)
                    .map(|(index, row)| table_row(row, &expanded, index == selected));
                let headers = Row::new([" Workspace", "Status", "Template", "Delta", "Location"])
                    .style(accent(PRIMARY).add_modifier(Modifier::BOLD));
                let spacing = column_spacing(area.width);
                frame.render_widget(
                    Table::new(rendered, widths(&all_rows, area.width, spacing))
                        .header(headers)
                        .column_spacing(spacing),
                    table_area,
                );
                let path = visible
                    .get(selected)
                    .map_or("", |row| row.node.name.as_str());
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(" ↑↓ ", accent(ACCENT).add_modifier(Modifier::BOLD)),
                        Span::raw("navigate  "),
                        Span::styled("Enter/click ", accent(ACCENT).add_modifier(Modifier::BOLD)),
                        Span::raw("expand  "),
                        Span::styled("q/Esc ", accent(ACCENT).add_modifier(Modifier::BOLD)),
                        Span::raw("exit  "),
                        Span::styled(path, muted()),
                    ])),
                    layout[1],
                );
            })?;
            let node = visible.get(selected).map(|row| row.node);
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
                        if let Some(node) = node
                            && !node.children.is_empty()
                            && !expanded.remove(node.name.as_str())
                        {
                            expanded.insert(node.name.as_str());
                        }
                    }
                    KeyCode::Right => {
                        if let Some(node) = node
                            && !node.children.is_empty()
                            && !expanded.insert(node.name.as_str())
                        {
                            selected = (selected + 1).min(visible.len().saturating_sub(1));
                        }
                    }
                    KeyCode::Left => {
                        if let Some(node) = node
                            && !expanded.remove(node.name.as_str())
                            && let Some((parent, _)) = node.name.rsplit_once(':')
                            && let Some(index) =
                                visible.iter().position(|row| row.node.name == parent)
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
                                if !row.node.children.is_empty()
                                    && !expanded.remove(row.node.name.as_str())
                                {
                                    expanded.insert(row.node.name.as_str());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Ok(())
    })
}
