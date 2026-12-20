use crate::{inline_terminal, output, palette, toolchain};
use anyhow::Result;
use benche::{Language, ScaffoldSpec};
use crossterm::event::{
    self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Language,
    Runtime,
    Code,
    Framework,
    Manager,
    Build,
    Install,
    Submit,
}

struct Form {
    spec: ScaffoldSpec,
    install: bool,
    fixed_language: bool,
    selected: usize,
}

impl Form {
    fn fields(&self) -> Vec<Field> {
        let mut fields = Vec::new();
        if !self.fixed_language {
            fields.push(Field::Language);
        }
        if self.spec.language == Language::Js {
            fields.extend([Field::Runtime, Field::Code]);
        }
        fields.push(Field::Framework);
        if self.spec.language == Language::Js {
            fields.push(Field::Manager);
        }
        if !self.spec.build_tools().is_empty() {
            fields.push(Field::Build);
        }
        fields.extend([Field::Install, Field::Submit]);
        fields
    }

    fn current(&self) -> Field {
        self.fields()[self.selected]
    }

    fn value(&self, field: Field) -> (&'static str, String) {
        match field {
            Field::Language => ("Language", self.spec.language.label().into()),
            Field::Runtime => ("Runtime", self.spec.runtime.clone()),
            Field::Code => (
                "Source",
                if self.spec.typescript {
                    "TypeScript"
                } else {
                    "JavaScript"
                }
                .into(),
            ),
            Field::Framework => ("Framework", self.spec.framework.clone()),
            Field::Manager => ("Package manager", self.spec.package_manager.clone()),
            Field::Build => ("Build tool", self.spec.build_tool.clone()),
            Field::Install => (
                "Missing tools",
                if self.install {
                    "Install automatically"
                } else {
                    "Require existing tools"
                }
                .into(),
            ),
            Field::Submit => ("", "Create workspace".into()),
        }
    }

    fn change(&mut self, direction: isize) {
        match self.current() {
            Field::Language => {
                let languages = Language::ALL;
                self.spec = ScaffoldSpec::new(cycle(&languages, &self.spec.language, direction));
            }
            Field::Runtime => {
                let runtime = cycle(
                    &["node", "bun", "deno"],
                    &self.spec.runtime.as_str(),
                    direction,
                );
                let runtime = runtime.to_owned();
                self.spec.set_runtime(&runtime);
            }
            Field::Code => self.spec.typescript = !self.spec.typescript,
            Field::Framework => {
                self.spec.framework = cycle(
                    self.spec.frameworks(),
                    &self.spec.framework.as_str(),
                    direction,
                )
                .into()
            }
            Field::Manager => {
                self.spec.package_manager = cycle(
                    self.spec.managers(),
                    &self.spec.package_manager.as_str(),
                    direction,
                )
                .into()
            }
            Field::Build => {
                self.spec.build_tool = cycle(
                    self.spec.build_tools(),
                    &self.spec.build_tool.as_str(),
                    direction,
                )
                .into()
            }
            Field::Install => self.install = !self.install,
            Field::Submit => {}
        }
    }

    fn move_selection(&mut self, direction: isize) {
        self.selected =
            (self.selected as isize + direction).rem_euclid(self.fields().len() as isize) as usize;
    }
}

fn cycle<T: Copy + PartialEq>(values: &[T], value: &T, direction: isize) -> T {
    let index = values.iter().position(|item| item == value).unwrap_or(0);
    values[(index as isize + direction).rem_euclid(values.len() as isize) as usize]
}

pub(crate) fn run(
    name: &str,
    language: Option<Language>,
    defaults: bool,
    install_tools: bool,
) -> Result<Option<(ScaffoldSpec, bool)>> {
    let spec = ScaffoldSpec::new(language.unwrap_or(Language::Js));
    if defaults || !inline_terminal::available() {
        return Ok(Some((spec, install_tools)));
    }
    let mut form = Form {
        spec,
        install: true,
        fixed_language: language.is_some(),
        selected: 0,
    };
    let mut submitted = false;
    let height = crossterm::terminal::size()?.1.clamp(8, 17);
    inline_terminal::run(height, |terminal| {
        loop {
            let mut origin = 0;
            terminal.draw(|frame| {
                let area = frame.area();
                origin = area.y;
                let accent = if output::styled() {
                    Style::default().fg(palette::ACCENT.tui())
                } else {
                    Style::default()
                };
                let primary = if output::styled() {
                    Style::default().fg(palette::PRIMARY.tui())
                } else {
                    Style::default()
                };
                let muted = Style::default().add_modifier(Modifier::DIM);
                let mut lines = vec![
                    Line::styled(
                        format!(" {} · {}", output::safe(name), form.spec.language.label()),
                        primary.add_modifier(Modifier::BOLD),
                    ),
                    Line::default(),
                ];
                for (index, field) in form.fields().iter().enumerate() {
                    let (label, value) = form.value(*field);
                    let selected = index == form.selected;
                    let indicator = if selected { " › " } else { "   " };
                    let style = if selected {
                        accent.add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                    };
                    lines.push(Line::from(vec![
                        Span::styled(indicator, accent),
                        Span::styled(format!("{label:17}"), muted),
                        Span::styled(value, style),
                        Span::styled(
                            if selected && *field != Field::Submit {
                                "  ‹ ›"
                            } else {
                                ""
                            },
                            muted,
                        ),
                    ]));
                }
                let missing = toolchain::missing(&form.spec);
                lines.push(Line::default());
                lines.push(Line::styled(
                    if missing.is_empty() {
                        " All required tools available".into()
                    } else {
                        format!(" Missing: {}", missing.join(", "))
                    },
                    if missing.is_empty() && output::styled() {
                        Style::default().fg(palette::SUCCESS.tui())
                    } else {
                        accent
                    },
                ));
                lines.push(Line::styled(
                    " Tab/↑↓ Navigate   ←→ Choose   Enter Select   Esc Cancel",
                    muted,
                ));
                let selected_line = form.selected as u16 + 2;
                let visible = area.height.saturating_sub(2);
                let scroll = selected_line.saturating_sub(visible.saturating_sub(1));
                frame.render_widget(
                    Paragraph::new(lines)
                        .block(
                            Block::default()
                                .borders(Borders::ALL)
                                .border_style(primary)
                                .title(" New project "),
                        )
                        .wrap(Wrap { trim: false })
                        .scroll((scroll, 0)),
                    area,
                );
            })?;
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => match key.code {
                    KeyCode::Esc => break,
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break,
                    KeyCode::Up | KeyCode::BackTab => form.move_selection(-1),
                    KeyCode::Down | KeyCode::Tab => form.move_selection(1),
                    KeyCode::Left => form.change(-1),
                    KeyCode::Right | KeyCode::Char(' ') => form.change(1),
                    KeyCode::Enter if form.current() == Field::Submit => {
                        submitted = true;
                        break;
                    }
                    KeyCode::Enter => form.move_selection(1),
                    _ => {}
                },
                Event::Mouse(mouse)
                    if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                        && mouse.row >= origin + 3 =>
                {
                    let selected_line = form.selected as u16 + 2;
                    let scroll = selected_line.saturating_sub(height.saturating_sub(3));
                    let row = (mouse.row - origin - 3 + scroll) as usize;
                    if row < form.fields().len() {
                        form.selected = row;
                        if form.current() == Field::Submit {
                            submitted = true;
                            break;
                        }
                        form.change(1);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    })?;
    Ok(submitted.then_some((form.spec, form.install || install_tools)))
}
