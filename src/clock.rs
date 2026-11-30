/// Glyph indices for six digits and two colons, in display order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Face([u8; 8]);

impl Face {
    pub const COLON: u8 = 10;

    pub fn new(hours: u16, minutes: u16, seconds: u16) -> Self {
        let [h1, h2] = digits(hours);
        let [m1, m2] = digits(minutes);
        let [s1, s2] = digits(seconds);
        Self([h1, h2, Self::COLON, m1, m2, Self::COLON, s1, s2])
    }

    pub fn glyph_count(show_seconds: bool) -> usize {
        if show_seconds { 8 } else { 5 }
    }

    pub fn glyphs(&self, show_seconds: bool) -> &[u8] {
        &self.0[..Self::glyph_count(show_seconds)]
    }
}

fn digits(value: u16) -> [u8; 2] {
    [(value / 10) as u8, (value % 10) as u8]
}

pub fn next_tick_delay(milliseconds: u16) -> u32 {
    1_000 - u32::from(milliseconds)
}

pub const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Date {
    weekday: u16,
    day: u16,
    month: u16,
}

impl Date {
    pub fn label(self) -> String {
        let weekday = WEEKDAYS[usize::from(self.weekday)];
        let month = MONTHS[usize::from(self.month - 1)];
        format!("{weekday}, {} {month}", self.day)
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
pub struct LocalTime {
    pub face: Face,
    pub date: Date,
}

#[cfg(windows)]
pub fn local_time() -> (LocalTime, u32) {
    use windows::Win32::System::SystemInformation::GetLocalTime;

    // SAFETY: GetLocalTime takes no caller-owned arguments.
    let now = unsafe { GetLocalTime() };
    (
        LocalTime {
            face: Face::new(now.wHour, now.wMinute, now.wSecond),
            date: Date {
                weekday: now.wDayOfWeek,
                day: now.wDay,
                month: now.wMonth,
            },
        },
        next_tick_delay(now.wMilliseconds),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_24_hour_time_with_fixed_width_and_midnight_rollover() {
        let display = |h, m, s, show_seconds| {
            Face::new(h, m, s)
                .glyphs(show_seconds)
                .iter()
                .map(|&glyph| b"0123456789:"[usize::from(glyph)])
                .collect::<Vec<_>>()
        };
        assert_eq!(display(9, 4, 7, true), b"09:04:07");
        assert_eq!(display(23, 59, 59, true), b"23:59:59");
        assert_eq!(display(0, 0, 0, true), b"00:00:00");
        assert_eq!(display(9, 4, 7, false), b"09:04");
        assert_eq!(display(9, 4, 8, false), b"09:04");
        assert_eq!(display(23, 59, 59, false), b"23:59");
        assert_eq!(display(0, 0, 0, false), b"00:00");
    }

    #[test]
    fn schedules_to_the_next_wall_clock_second() {
        assert_eq!(next_tick_delay(0), 1_000);
        assert_eq!(next_tick_delay(125), 875);
        assert_eq!(next_tick_delay(999), 1);
    }

    #[test]
    fn formats_the_date_with_full_names_and_an_unpadded_day() {
        let new_year = Date {
            weekday: 5,
            day: 1,
            month: 1,
        };
        let new_years_eve = Date {
            weekday: 4,
            day: 31,
            month: 12,
        };
        assert_eq!(new_years_eve.label(), "Thursday, 31 December");
        assert_eq!(new_year.label(), "Friday, 1 January");
    }
}
