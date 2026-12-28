//! The colours, type and measures of the interface: eXposition's dark and light
//! themes with the Slate Blue accent, and the size of source text.
//!
//! A colour is read where it is used, inside a style or while painting. Then a
//! change of theme reaches everything that is open without making it anew.

use floem::prelude::*;
use floem::style::{BoxShadow, Style};
use floem::taffy::Overflow;
use floem::text::{FONT_CONTEXT, FamilyOwned, FontWeight};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
}

/// The size of source text, and how far it can be changed.
pub const CODE_SIZE: usize = 13;
pub const CODE_SIZES: (usize, usize) = (10, 24);

thread_local! {
    // These belong to no view, so that they outlive every one.
    static APPEARANCE: RwSignal<Appearance> = Scope::new().create_rw_signal(Appearance::default());
    static CODE: RwSignal<usize> = Scope::new().create_rw_signal(CODE_SIZE);
    static BY_KEY: RwSignal<bool> = Scope::new().create_rw_signal(false);
}

/// The keyboard is used to get around, so it shows where it is. Floem knows this
/// only of its own steps, and here most are taken by the window.
pub fn set_by_key(is_by_key: bool) {
    BY_KEY.with(|now| {
        if now.get_untracked() != is_by_key {
            now.set(is_by_key);
        }
    });
}

pub fn appearance() -> Appearance {
    APPEARANCE.with(|appearance| appearance.get())
}

pub fn set_appearance(appearance: Appearance) {
    APPEARANCE.with(|now| now.set(appearance));
}

/// The size of the source of papers and Lean files.
pub fn code_size() -> usize {
    CODE.with(|size| size.get())
}

pub fn set_code_size(size: usize) {
    CODE.with(|now| now.set(size.clamp(CODE_SIZES.0, CODE_SIZES.1)));
}

/// The height of a line of source: 20 at the usual size.
pub fn code_row() -> f32 {
    (code_size() as f32 * 20.0 / 13.0).round()
}

/// The conversation is set larger with the source, in this proportion.
pub fn chat_scale() -> f64 {
    code_size() as f64 / CODE_SIZE as f64
}

/// The size of its text: 14.5 at the usual size.
pub fn chat_size() -> f32 {
    14.5 * chat_scale() as f32
}

pub const fn hex(rgb: u32) -> Color {
    Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const fn clear(rgb: u32, alpha: u8) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, alpha)
}

/// The one for the theme in use.
pub fn pick<T>(dark: T, light: T) -> T {
    match appearance() {
        Appearance::Dark => dark,
        Appearance::Light => light,
    }
}

macro_rules! colours {
    ($($name:ident: $dark:expr, $light:expr;)*) => {
        $(pub fn $name() -> Color {
            pick($dark, $light)
        })*
    };
}

// Each in the dark and in the light theme.
colours! {
    // Planes, from the window up.
    base: hex(0x141516), hex(0xe8e9ea);
    sunken: hex(0x1a1b1d), hex(0xf3f3f4);
    plane: hex(0x1b1c1f), hex(0xf4f4f5);
    surface: hex(0x1f2022), hex(0xffffff);
    raised: hex(0x27282b), hex(0xffffff);
    hover: hex(0x2b2c2f), hex(0xe7e8e9);
    active: hex(0x333438), hex(0xdcdddf);
    ring: clear(0xffffff, 12), clear(0x000000, 18);
    line: clear(0xffffff, 8), clear(0x10141c, 12);

    text: hex(0xe4e5e7), hex(0x1c1d20);
    strong: hex(0xffffff), hex(0x000000);
    muted: hex(0xabaeb4), hex(0x484b52);
    subtle: hex(0x969aa1), hex(0x5b5e66);
    disabled: hex(0x62656b), hex(0xa2a5ab);

    border: hex(0x2d2e31), hex(0xdadbde);
    border_subtle: hex(0x242527), hex(0xe8e8ea);
    border_strong: hex(0x737780), hex(0x7e828a);

    accent: hex(0x5974a0), hex(0x46638f);
    accent_hover: hex(0x536c95), hex(0x3f5a83);
    accent_active: hex(0x435e86), hex(0x385077);
    accent_text: hex(0xa4bde1), hex(0x3a5784);
    accent_subtle: hex(0x222b38), hex(0xe8edf4);
    accent_strong: hex(0x2b3a4f), hex(0xd6dfec);
    accent_line: hex(0x7f9fcf), hex(0x46638f);
    focus: hex(0x7199d6), hex(0x3d6fc4);
    selection: hex(0x2f4260), hex(0xcfdbec);

    danger_solid: hex(0xb42d31), hex(0xb03035);
    tooltip: hex(0x3c3e42), hex(0x1c1e21);
    tooltip_text: hex(0xf4f5f5), hex(0xf4f5f5);
    scrollbar: clear(0x969aa1, 77), clear(0x5b5e66, 82);
    shadow: clear(0x000000, 97), clear(0x10141c, 31);
    shadow_strong: clear(0x000000, 153), clear(0x10141c, 56);

    // The conversation.
    conversation: hex(0x1b1c1f), hex(0xfcfcfd);
    request: hex(0x506e9f), hex(0x46669b);
    reply: hex(0x303237), hex(0xe7e8ec);
    reply_text: hex(0xf1f2f5), hex(0x1f2229);
    reply_faint: hex(0xb5bac5), hex(0x555e6f);
    reply_line: hex(0x45474e), hex(0xced2dc);
    reply_hover: hex(0x41454d), hex(0xd7dbe4);
    dots: hex(0xd3d6de), hex(0x5a6070);

    code_plane: hex(0x222428), hex(0xf6f7fa);
    code_word: hex(0xd2b4ff), hex(0x7047a7);
    code_name: hex(0xaec9f6), hex(0x37547e);
    code_number: hex(0xffc491), hex(0xa04412);
    code_output: hex(0x93dcbb), hex(0x247154);
}

/// The base, a sheet on it, text and borders of a theme that need not be the one
/// in use.
pub fn swatch(appearance: Appearance) -> [Color; 4] {
    match appearance {
        Appearance::Dark => [hex(0x141516), hex(0x1f2022), hex(0x62656b), hex(0x2d2e31)],
        Appearance::Light => [hex(0xe8e9ea), hex(0xffffff), hex(0xa2a5ab), hex(0xdadbde)],
    }
}

/// The text, plane and border of a status.
#[derive(Clone, Copy, PartialEq)]
pub struct Tone {
    pub text: Color,
    pub plane: Color,
    pub border: Color,
}

const fn tone(text: u32, plane: u32, border: u32) -> Tone {
    Tone { text: hex(text), plane: hex(plane), border: hex(border) }
}

pub fn danger() -> Tone {
    pick(tone(0xf09a9b, 0x2c1c1c, 0x553435), tone(0x842a2d, 0xf8f2f2, 0xe2cbcc))
}

pub fn warning() -> Tone {
    pick(tone(0xe4cc8b, 0x2c271c, 0x554d34), tone(0x725207, 0xf8f6f2, 0xe2dbcb))
}

pub fn success() -> Tone {
    pick(tone(0xb3d495, 0x222a1c, 0x3f5233), tone(0x30631b, 0xf1f6ec, 0xcddfc0))
}

pub fn info() -> Tone {
    pick(tone(0x97d2d8, 0x1c2a2c, 0x345255), tone(0x1a5f6d, 0xf2f7f8, 0xcbdee2))
}

pub fn neutral() -> Tone {
    pick(tone(0xabaeb4, 0x27282b, 0x2d2e31), tone(0x484b52, 0xefeff0, 0xd9dadc))
}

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
        self.background(plane).border_radius(12.0).ring(ring()).flex_col().min_width(0.0).min_height(0.0)
    }

    fn floating(self) -> Self {
        let near = BoxShadow::new().color(shadow()).blur_radius(2.0).top_offset(1.0).bottom_offset(-1.0);
        let far =
            BoxShadow::new().color(shadow_strong()).blur_radius(24.0).spread(-10.0).top_offset(8.0).bottom_offset(-8.0);
        self.apply_box_shadows(vec![far, near])
    }

    fn ring(self, color: Color) -> Self {
        self.border(1.0).border_color(color)
    }

    fn focus_ring(self) -> Self {
        let ring = |s: Self| s.outline(2.0).outline_color(focus());
        let is_by_key = BY_KEY.with(|now| now.get());
        self.focus_visible(ring).apply_if(is_by_key, |s| s.focus(ring))
    }

    fn icon(self, size: f64) -> Self {
        self.size(size, size).flex_shrink(0.0).overflow_x(Overflow::Hidden).overflow_y(Overflow::Hidden)
    }
}
