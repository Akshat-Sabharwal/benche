#[derive(Clone, Copy)]
pub struct Rgb(u8, u8, u8);

pub const PRIMARY: Rgb = Rgb(214, 214, 176);
pub const ACCENT: Rgb = Rgb(199, 156, 91);
pub const SUCCESS: Rgb = Rgb(103, 176, 100);
pub const FAILURE: Rgb = Rgb(176, 105, 100);

impl Rgb {
    pub fn ansi(self, bold: bool) -> String {
        let Self(r, g, b) = self;
        format!("{}38;2;{r};{g};{b}", if bold { "1;" } else { "" })
    }

    pub fn table(self) -> comfy_table::Color {
        let Self(r, g, b) = self;
        comfy_table::Color::Rgb { r, g, b }
    }

    pub fn tui(self) -> ratatui::style::Color {
        let Self(r, g, b) = self;
        ratatui::style::Color::Rgb(r, g, b)
    }
}
