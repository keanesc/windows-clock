#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn from_argb(argb: u32) -> Self {
        let [_, red, green, blue] = argb.to_be_bytes();
        Self(red, green, blue)
    }

    /// GDI's 65 grayscale coverage levels mapped to premultiplied BGRA.
    pub fn palette(self, opacity_percent: u8) -> [u32; 65] {
        std::array::from_fn(|coverage| {
            let alpha =
                ((coverage as u32 * u32::from(opacity_percent) * 255 + 3_200) / 6_400) as u8;
            let premultiply =
                |channel: u8| ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8;
            u32::from_le_bytes([
                premultiply(self.2),
                premultiply(self.1),
                premultiply(self.0),
                alpha,
            ])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_grayscale_coverage_and_opacity_in_bgra_order() {
        let palette = Rgb::from_argb(0x1280_40ff).palette(80);
        assert_eq!(palette[0], 0);
        assert_eq!(palette[32].to_le_bytes(), [102, 26, 51, 102]);
        assert_eq!(palette[64].to_le_bytes(), [204, 51, 102, 204]);
        assert_eq!(Rgb(1, 2, 3).palette(100)[64].to_le_bytes(), [3, 2, 1, 255]);
    }
}
