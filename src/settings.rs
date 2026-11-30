#[cfg(windows)]
use std::{fs, io, path::PathBuf};

pub const FONT_SIZES: [u16; 10] = [32, 48, 64, 80, 96, 128, 160, 192, 224, 256];
pub const OPACITIES: [u8; 6] = [30, 50, 65, 75, 85, 100];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    pub always_on_top: bool,
    pub click_through: bool,
    pub show_seconds: bool,
    pub opacity: u8,
    pub font_size: u16,
    pub center: Option<(i32, i32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            always_on_top: false,
            click_through: false,
            show_seconds: false,
            opacity: 85,
            font_size: 160,
            center: None,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "always_on_top" => settings.always_on_top = value.parse().unwrap_or(false),
                "click_through" => settings.click_through = value.parse().unwrap_or(false),
                "show_seconds" => settings.show_seconds = value.parse().unwrap_or(false),
                "opacity" => settings.opacity = preset(&OPACITIES, value, Self::default().opacity),
                "font_size" => {
                    settings.font_size = preset(&FONT_SIZES, value, Self::default().font_size);
                }
                "center" => {
                    settings.center = value
                        .split_once(',')
                        .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)));
                }
                _ => {}
            }
        }
        settings
    }

    fn encode(self) -> String {
        use std::fmt::Write;

        let mut text = format!(
            "always_on_top={}\nclick_through={}\nshow_seconds={}\nopacity={}\nfont_size={}\n",
            self.always_on_top, self.click_through, self.show_seconds, self.opacity, self.font_size
        );
        if let Some((x, y)) = self.center {
            let _ = writeln!(text, "center={x},{y}");
        }
        text
    }

    #[cfg(windows)]
    pub fn load() -> Self {
        use std::io::Read;

        const MAX_BYTES: u64 = 4 * 1024;
        let Some(file) = settings_path().and_then(|path| fs::File::open(path).ok()) else {
            return Self::default();
        };
        let mut text = String::new();
        match file.take(MAX_BYTES + 1).read_to_string(&mut text) {
            Ok(bytes) if bytes as u64 <= MAX_BYTES => Self::parse(&text),
            _ => Self::default(),
        }
    }

    #[cfg(windows)]
    pub fn save(self) -> io::Result<()> {
        use std::io::Write;

        let Some(path) = settings_path() else {
            return Ok(());
        };
        fs::create_dir_all(path.with_file_name(""))?;
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let write = || {
            let mut file = fs::File::create(&temporary)?;
            file.write_all(self.encode().as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &path)
        };
        let result = write();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

fn preset<T: Copy + PartialEq + std::str::FromStr>(options: &[T], value: &str, default: T) -> T {
    value
        .parse()
        .ok()
        .filter(|parsed| options.contains(parsed))
        .unwrap_or(default)
}

#[cfg(windows)]
fn settings_path() -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty())?;
    Some(PathBuf::from(root).join("NiceClock").join("settings.ini"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_values_do_not_discard_valid_preferences() {
        assert_eq!(
            Settings::parse(
                "always_on_top=true\nclick_through=yes\nopacity=0\nfont_size=224\ncenter=-900, 300\nfuture=1"
            ),
            Settings {
                always_on_top: true,
                font_size: 224,
                center: Some((-900, 300)),
                ..Settings::default()
            }
        );
        assert_eq!(
            Settings::parse("center=12,error\nfont_size=10000"),
            Settings::default()
        );
    }

    #[test]
    fn round_trips_settings_with_or_without_a_position() {
        assert!(!Settings::default().show_seconds);
        assert!(!Settings::parse("opacity=65").show_seconds);
        assert!(!Settings::parse("show_seconds=invalid").show_seconds);
        for center in [None, Some((-450, -640))] {
            let settings = Settings {
                center,
                click_through: true,
                show_seconds: true,
                opacity: 65,
                font_size: 32,
                ..Settings::default()
            };
            assert_eq!(Settings::parse(&settings.encode()), settings);
        }
        assert_eq!(
            Settings::parse(&Settings::default().encode()),
            Settings::default()
        );
    }
}
