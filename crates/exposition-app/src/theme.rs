//! The colours, type and measures of the interface: eXposition's dark theme
//! with the Slate Blue accent.

use floem::prelude::*;
use floem::style::{BoxShadow, Style};
use floem::taffy::Overflow;
use floem::text::{FONT_CONTEXT, FamilyOwned, FontWeight};

const fn hex(rgb: u32) -> Color {
    Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const fn clear(rgb: u32, alpha: u8) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, alpha)
}

// Planes, from the window up.
pub const BASE: Color = hex(0x141516);
pub const SUNKEN: Color = hex(0x1a1b1d);
pub const PLANE: Color = hex(0x1b1c1f);
pub const SURFACE: Color = hex(0x1f2022);
pub const RAISED: Color = hex(0x27282b);
pub const HOVER: Color = hex(0x2b2c2f);
pub const ACTIVE: Color = hex(0x333438);
pub const RING: Color = clear(0xffffff, 12);

pub const TEXT: Color = hex(0xe4e5e7);
pub const MUTED: Color = hex(0xabaeb4);
pub const SUBTLE: Color = hex(0x969aa1);
pub const DISABLED: Color = hex(0x62656b);

pub const BORDER: Color = hex(0x2d2e31);
pub const BORDER_SUBTLE: Color = hex(0x242527);
pub const BORDER_STRONG: Color = hex(0x737780);

pub const ACCENT: Color = hex(0x5974a0);
pub const ACCENT_HOVER: Color = hex(0x536c95);
pub const ACCENT_ACTIVE: Color = hex(0x435e86);
pub const ACCENT_TEXT: Color = hex(0xa4bde1);
pub const ACCENT_SUBTLE: Color = hex(0x222b38);
pub const ACCENT_STRONG: Color = hex(0x2b3a4f);
pub const ACCENT_LINE: Color = hex(0x7f9fcf);
pub const FOCUS: Color = hex(0x7199d6);
pub const SELECTION: Color = hex(0x2f4260);

/// The text, plane and border of a status.
#[derive(Clone, Copy, PartialEq)]
pub struct Tone {
    pub text: Color,
    pub plane: Color,
    pub border: Color,
}

pub const DANGER: Tone = Tone { text: hex(0xf09a9b), plane: hex(0x2c1c1c), border: hex(0x553435) };
pub const WARNING: Tone = Tone { text: hex(0xe4cc8b), plane: hex(0x2c271c), border: hex(0x554d34) };
pub const SUCCESS: Tone = Tone { text: hex(0xb3d495), plane: hex(0x222a1c), border: hex(0x3f5233) };
pub const INFO: Tone = Tone { text: hex(0x97d2d8), plane: hex(0x1c2a2c), border: hex(0x345255) };
pub const NEUTRAL: Tone = Tone { text: MUTED, plane: RAISED, border: BORDER };
pub const DANGER_SOLID: Color = hex(0xb42d31);

pub const TOOLTIP: Color = hex(0x3c3e42);
pub const TOOLTIP_TEXT: Color = hex(0xf4f5f5);
pub const SCROLLBAR: Color = clear(0x969aa1, 77);
pub const SHADOW: Color = clear(0x000000, 97);
pub const SHADOW_STRONG: Color = clear(0x000000, 153);

// Measures.
pub const TITLE_BAR: f64 = 46.0;
pub const PANE_HEADER: f64 = 40.0;
pub const STATUS_BAR: f64 = 26.0;
pub const GAP: f64 = 8.0;

/// The last of them has the signs of mathematics that the others lack.
pub const SANS: &str = "eXposition Sans, Segoe UI Symbol";
pub const MONO: &str = "Cascadia Code, Cascadia Mono, Consolas, Segoe UI Symbol, monospace";
/// Mathematics in a conversation.
pub const MATH: &str = "Cambria, STIX Two Text, Georgia, serif";

pub fn families(list: &str) -> Vec<FamilyOwned> {
    FamilyOwned::parse_list(list).collect()
}

pub fn register_fonts() {
    let mut fonts = FONT_CONTEXT.lock();
    for font in [
        include_bytes!("../assets/fonts/eXpositionSans-Regular.ttf").as_slice(),
        include_bytes!("../assets/fonts/eXpositionSans-Medium.ttf").as_slice(),
        include_bytes!("../assets/fonts/eXpositionSans-Semibold.ttf").as_slice(),
    ] {
        fonts.collection.register_fonts(font.to_vec().into(), None);
    }
}

/// Style shorthands of this interface.
pub trait StyleExt {
    fn medium(self) -> Self;
    fn semibold(self) -> Self;
    /// A region of the window: a plane with a hairline ring.
    fn sheet(self, plane: Color) -> Self;
    /// A plane that floats above a sheet.
    fn floating(self) -> Self;
    fn ring(self, color: Color) -> Self;
    fn focus_ring(self) -> Self;
    /// The box of an icon. It clips, since Floem counts the natural size of an
    /// SVG as content that can be scrolled to.
    fn icon(self, size: f64) -> Self;
}

impl StyleExt for Style {
    fn medium(self) -> Self {
        self.font_weight(FontWeight::MEDIUM)
    }

    fn semibold(self) -> Self {
        self.font_weight(FontWeight::SEMI_BOLD)
    }

    fn sheet(self, plane: Color) -> Self {
        self.background(plane).border_radius(12.0).ring(RING).flex_col().min_width(0.0).min_height(0.0)
    }

    fn floating(self) -> Self {
        let near = BoxShadow::new().color(SHADOW).blur_radius(2.0).top_offset(1.0).bottom_offset(-1.0);
        let far =
            BoxShadow::new().color(SHADOW_STRONG).blur_radius(24.0).spread(-10.0).top_offset(8.0).bottom_offset(-8.0);
        self.apply_box_shadows(vec![far, near])
    }

    fn ring(self, color: Color) -> Self {
        self.border(1.0).border_color(color)
    }

    fn focus_ring(self) -> Self {
        self.focus_visible(|s| s.outline(2.0).outline_color(FOCUS))
    }

    fn icon(self, size: f64) -> Self {
        self.size(size, size).flex_shrink(0.0).overflow_x(Overflow::Hidden).overflow_y(Overflow::Hidden)
    }
}
