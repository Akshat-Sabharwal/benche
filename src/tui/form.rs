use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};

use super::view::{accent, dim, panel, primary};

pub(crate) enum FieldValue {
    Text(String),
    Choice { options: Vec<String>, index: usize },
    Toggle(bool),
}

pub(crate) struct Field {
    pub label: String,
    pub value: FieldValue,
}

impl Field {
    pub fn text(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: FieldValue::Text(value.into()),
        }
    }
    pub fn choice(label: impl Into<String>, options: Vec<String>, index: usize) -> Self {
        let index = index.min(options.len().saturating_sub(1));
        Self {
            label: label.into(),
            value: FieldValue::Choice { options, index },
        }
    }
    pub fn toggle(label: impl Into<String>, value: bool) -> Self {
        Self {
            label: label.into(),
            value: FieldValue::Toggle(value),
        }
    }
    pub fn as_text(&self) -> &str {
        match &self.value {
            FieldValue::Text(value) => value,
            FieldValue::Choice { options, index } => options.get(*index).map_or("", String::as_str),
            FieldValue::Toggle(_) => "",
        }
    }
    pub fn as_bool(&self) -> bool {
        matches!(self.value, FieldValue::Toggle(true))
    }
}

pub(crate) enum FormEvent {
    Continue,
    Submit,
    Cancel,
}

pub(crate) struct Form {
    pub title: String,
    pub fields: Vec<Field>,
    pub selected: usize,
    pub note: String,
    cursor: usize,
}

impl Form {
    pub fn new(title: impl Into<String>, fields: Vec<Field>, note: impl Into<String>) -> Self {
        let cursor = fields
            .first()
            .map_or(0, |field| field.as_text().chars().count());
        Self {
            title: title.into(),
            fields,
            selected: 0,
            note: note.into(),
            cursor,
        }
    }
    pub fn handle_key(&mut self, key: KeyEvent) -> FormEvent {
        match key.code {
            KeyCode::Esc => return FormEvent::Cancel,
            KeyCode::Enter => return FormEvent::Submit,
            KeyCode::Tab | KeyCode::Down => {
                if !self.fields.is_empty() {
                    self.select((self.selected + 1) % self.fields.len());
                }
            }
            KeyCode::BackTab | KeyCode::Up => {
                if !self.fields.is_empty() {
                    self.select((self.selected + self.fields.len() - 1) % self.fields.len());
                }
            }
            KeyCode::Left | KeyCode::Right => {
                if let Some(field) = self.fields.get_mut(self.selected) {
                    match &mut field.value {
                        FieldValue::Choice { options, index } if !options.is_empty() => {
                            *index = if key.code == KeyCode::Right {
                                (*index + 1) % options.len()
                            } else {
                                (*index + options.len() - 1) % options.len()
                            };
                        }
                        FieldValue::Toggle(value) => *value = !*value,
                        FieldValue::Text(value) => {
                            self.cursor = if key.code == KeyCode::Right {
                                (self.cursor + 1).min(value.chars().count())
                            } else {
                                self.cursor.saturating_sub(1)
                            };
                        }
                        _ => {}
                    }
                }
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(Field {
                    value: FieldValue::Text(value),
                    ..
                }) = self.fields.get_mut(self.selected)
                {
                    value.clear();
                    self.cursor = 0;
                }
            }
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => {
                self.cursor = self
                    .fields
                    .get(self.selected)
                    .map_or(0, |field| field.as_text().chars().count())
            }
            KeyCode::Backspace | KeyCode::Delete => {
                if let Some(Field {
                    value: FieldValue::Text(value),
                    ..
                }) = self.fields.get_mut(self.selected)
                {
                    if key.code == KeyCode::Backspace && self.cursor > 0 {
                        self.cursor = self.cursor.saturating_sub(1);
                        if let Some((index, _)) = value.char_indices().nth(self.cursor) {
                            value.remove(index);
                        }
                    } else if key.code == KeyCode::Delete
                        && let Some((index, _)) = value.char_indices().nth(self.cursor)
                    {
                        value.remove(index);
                    }
                }
            }
            KeyCode::Char(ch)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(Field {
                    value: FieldValue::Text(value),
                    ..
                }) = self.fields.get_mut(self.selected)
                {
                    let index = value
                        .char_indices()
                        .nth(self.cursor)
                        .map_or(value.len(), |(index, _)| index);
                    value.insert(index, ch);
                    self.cursor += 1;
                } else if ch == ' '
                    && let Some(Field {
                        value: FieldValue::Toggle(value),
                        ..
                    }) = self.fields.get_mut(self.selected)
                {
                    *value = !*value;
                }
            }
            _ => {}
        }
        FormEvent::Continue
    }
    fn select(&mut self, index: usize) {
        self.selected = index;
        self.cursor = self
            .fields
            .get(index)
            .map_or(0, |field| field.as_text().chars().count());
    }
    pub fn paste(&mut self, text: &str) {
        if let Some(Field {
            value: FieldValue::Text(value),
            ..
        }) = self.fields.get_mut(self.selected)
        {
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            let index = value
                .char_indices()
                .nth(self.cursor)
                .map_or(value.len(), |(index, _)| index);
            value.insert_str(index, &text);
            self.cursor += text.chars().count();
        }
    }
    fn note(&self) -> Paragraph<'_> {
        Paragraph::new(self.note.as_str())
            .wrap(Wrap { trim: true })
            .style(dim())
    }

    // Use the same field viewport for drawing and pointer hit testing.
    fn layout(&self, modal: Rect) -> [Rect; 5] {
        let inner = panel("", true).inner(modal);
        let space = u16::from(inner.height >= 7);
        let note = self
            .note()
            .line_count(inner.width)
            .min(inner.height.saturating_sub(4) as usize) as u16;
        Layout::vertical([
            Constraint::Length(space),
            Constraint::Min(1),
            Constraint::Length(space),
            Constraint::Length(note),
            Constraint::Length(1),
        ])
        .areas(inner)
    }

    pub fn click(&mut self, modal: Rect, row: u16) {
        let [_, fields, ..] = self.layout(modal);
        let start = self
            .selected
            .saturating_add(1)
            .saturating_sub(fields.height as usize);
        if row >= fields.y && row < fields.bottom() {
            let index = start + usize::from(row - fields.y);
            if index < self.fields.len() {
                self.select(index);
            }
        }
    }
    pub fn render(&self, frame: &mut Frame, area: Rect) -> Rect {
        let width = area.width.min(72);
        let note = self.note().line_count(width.saturating_sub(4));
        let height = area
            .height
            .min((self.fields.len() + note + 5).min(u16::MAX as usize) as u16);
        let modal = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, modal);
        frame.render_widget(
            panel(Line::styled(format!(" {} ", self.title), primary()), true),
            modal,
        );
        let [_, inner, _, note, shortcuts] = self.layout(modal);
        let visible = inner.height as usize;
        let start = self.selected.saturating_add(1).saturating_sub(visible);
        let label_width = self
            .fields
            .iter()
            .map(|field| field.label.chars().count())
            .max()
            .unwrap_or(0)
            .min((inner.width / 2) as usize);
        let lines: Vec<_> = self
            .fields
            .iter()
            .enumerate()
            .skip(start)
            .take(visible)
            .map(|(i, field)| {
                let value = match &field.value {
                    FieldValue::Text(value) if i == self.selected => {
                        let mut display = crate::output::safe(value);
                        let index = display
                            .char_indices()
                            .nth(self.cursor)
                            .map_or(display.len(), |(index, _)| index);
                        display.insert(index, '▏');
                        let room = (inner.width as usize).saturating_sub(label_width + 5);
                        display
                            .chars()
                            .skip(self.cursor.saturating_sub(room))
                            .collect()
                    }
                    FieldValue::Text(value) => crate::output::safe(value),
                    FieldValue::Choice { options, index } => {
                        format!("‹ {} ›", options.get(*index).map_or("", String::as_str))
                    }
                    FieldValue::Toggle(value) => if *value { "[x]" } else { "[ ]" }.to_owned(),
                };
                let style = if i == self.selected {
                    accent()
                } else {
                    Style::default()
                };
                Line::from(vec![
                    Span::styled(if i == self.selected { "› " } else { "  " }, style),
                    Span::styled(
                        format!(
                            "{:label_width$}  ",
                            field.label.chars().take(label_width).collect::<String>()
                        ),
                        Style::default().add_modifier(Modifier::DIM),
                    ),
                    Span::styled(value, style),
                ])
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), inner);
        frame.render_widget(self.note(), note);
        let hints = if shortcuts.width >= 51 {
            "Tab/↑↓ move   ←→ choose   Enter submit   Esc cancel"
        } else if shortcuts.width >= 34 {
            "Tab move   Enter submit   Esc back"
        } else {
            "Enter submit  Esc back"
        };
        frame.render_widget(Paragraph::new(Line::styled(hints, primary())), shortcuts);
        modal
    }
}
