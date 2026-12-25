//! Page images, cut into tiles of one size.
//!
//! Floem's renderer keeps every image in one square texture. It starts that
//! texture over once it is 70 % full, and never retries an image that found no
//! room before that. Pages of many sizes leave gaps, so the texture can run out
//! of room long before the mark, and a page then stays blank. Tiles of one size
//! leave none.

/// The side of a tile in pixels. Eight fit side by side in the texture.
pub const TILE: u32 = 496;
/// The renderer makes its texture twice as wide as the widest image it has
/// seen. Drawing one this wide gives room for 64 tiles.
pub const WIDEST: u32 = 2048;

/// The tiles of an image, row by row. Those at the right and at the bottom are
/// filled up with transparent pixels.
pub fn cut(rgba: &[u8], width: u32, height: u32) -> Vec<Vec<u8>> {
    let (tile, row) = (TILE as usize * 4, width as usize * 4);
    let mut tiles = Vec::new();
    for top in (0..height).step_by(TILE as usize) {
        for left in (0..width).step_by(TILE as usize) {
            let mut pixels = vec![0; tile * TILE as usize];
            let length = ((width - left).min(TILE) * 4) as usize;
            for y in top..height.min(top + TILE) {
                let from = y as usize * row + left as usize * 4;
                let to = (y - top) as usize * tile;
                pixels[to..to + length].copy_from_slice(&rgba[from..from + length]);
            }
            tiles.push(pixels);
        }
    }
    tiles
}

/// How many tiles lie side by side in an image of this width.
pub fn columns(width: u32) -> usize {
    width.div_ceil(TILE) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The renderer's texture: its packer, its padding and its 70 % mark.
    struct Texture {
        packer: rect_packer::Packer,
        used: i32,
    }

    const SIDE: i32 = 2 * WIDEST as i32;
    const PADDING: i32 = 6;

    impl Texture {
        fn new() -> Self {
            let config =
                rect_packer::Config { width: SIDE, height: SIDE, border_padding: PADDING, rectangle_padding: PADDING };
            Self { packer: rect_packer::Packer::new(config), used: 0 }
        }

        fn add(&mut self, width: u32, height: u32) -> bool {
            let placed = self.packer.pack(width as i32, height as i32, false).is_some();
            if placed {
                self.used += (width as i32 + PADDING) * (height as i32 + PADDING);
            }
            placed
        }

        fn starts_over(&self) -> bool {
            self.used as f32 / (SIDE * SIDE) as f32 > 0.7
        }

        /// The wide image that sets the size, and the icons of the window.
        fn with_icons(count: u32) -> Self {
            let mut texture = Self::new();
            assert!(texture.add(WIDEST, 1));
            for icon in 0..count {
                assert!(texture.add(14 + icon % 3, 14 + icon % 3));
            }
            texture
        }
    }

    #[test]
    fn a_full_texture_always_starts_over() {
        for icons in [0, 40, 200, 500] {
            let mut texture = Texture::with_icons(icons);
            let mut tiles = 0;
            while texture.add(TILE, TILE) {
                tiles += 1;
            }
            assert!(texture.starts_over(), "stuck after {tiles} tiles beside {icons} icons");
            assert!(tiles >= 48, "{tiles} tiles beside {icons} icons");
        }
    }

    /// What went wrong before pages were cut: some sizes never reach the mark.
    #[test]
    fn whole_pages_can_fill_the_texture_without_starting_it_over() {
        let mut texture = Texture::with_icons(40);
        while texture.add(1428, 1848) {}
        assert!(!texture.starts_over());
    }

    #[test]
    fn tiles_hold_the_image_and_nothing_else() {
        let (width, height) = (TILE + 10, TILE + 3);
        let image: Vec<u8> =
            (0..width * height).flat_map(|i| [i as u8, (i >> 8) as u8, (i >> 16) as u8, 255]).collect();
        let tiles = cut(&image, width, height);
        assert_eq!((columns(width), tiles.len()), (2, 4));
        let pixel = |bytes: &[u8], width: u32, x: u32, y: u32| {
            let at = ((y * width + x) * 4) as usize;
            <[u8; 4]>::try_from(&bytes[at..at + 4]).unwrap()
        };
        for (x, y) in [(0, 0), (TILE - 1, TILE - 1), (TILE, 0), (width - 1, 5), (3, TILE), (width - 1, height - 1)] {
            let tile = &tiles[(y / TILE) as usize * 2 + (x / TILE) as usize];
            assert_eq!(pixel(tile, TILE, x % TILE, y % TILE), pixel(&image, width, x, y), "{x}, {y}");
        }
        assert_eq!(pixel(&tiles[3], TILE, 10, 0), [0; 4]);
        assert_eq!(pixel(&tiles[3], TILE, 0, 3), [0; 4]);
    }
}
