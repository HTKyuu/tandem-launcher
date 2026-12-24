//! How numbers, times and names are written.

use crate::app::usage::Usage;

const MB: f64 = 1024. * 1024.;

/// `349 MB` or `1.4 GB`, counted as in Task Manager.
pub fn bytes(count: f64) -> String {
    let mb = (count / MB).round();
    match mb < 1000. {
        true => format!("{mb} MB"),
        false => format!("{:.1} GB", count / MB / 1024.),
    }
}

/// `0 %`, `2.5 %` or `13 %`.
pub fn percent(value: f64) -> String {
    match value > 0. && value < 9.95 {
        true => format!("{value:.1} %"),
        false => format!("{} %", value.round()),
    }
}

/// `0:08`, `12:06` or `1:02:03`.
pub fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// `1 account` or `3 accounts`.
pub fn accounts(count: usize) -> String {
    match count {
        1 => "1 account".to_owned(),
        _ => format!("{count} accounts"),
    }
}

/// One of the four things that are measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Cpu,
    Ram,
    Gpu,
    Vram,
}

pub const KINDS: [Kind; 4] = [Kind::Cpu, Kind::Ram, Kind::Gpu, Kind::Vram];

impl Kind {
    pub fn of(self, usage: &Usage) -> Option<f64> {
        match self {
            Kind::Cpu => Some(usage.cpu),
            Kind::Ram => Some(usage.ram as f64),
            Kind::Gpu => usage.gpu,
            Kind::Vram => usage.vram.map(|vram| vram as f64),
        }
    }

    pub fn text(self, value: f64) -> String {
        match self {
            Kind::Cpu | Kind::Gpu => percent(value),
            Kind::Ram | Kind::Vram => bytes(value),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Cpu => "CPU",
            Kind::Ram => "RAM",
            Kind::Gpu => "GPU",
            Kind::Vram => "Video memory",
        }
    }

    /// The line never goes over all of the height for less than this, or an
    /// account that does nothing would look busy.
    pub fn least_top(self) -> f64 {
        match self {
            Kind::Cpu => 4.,
            Kind::Ram => 512. * MB,
            Kind::Gpu => 10.,
            Kind::Vram => 128. * MB,
        }
    }
}

/// The last values, one for each second.
#[derive(Clone, Debug, Default)]
pub struct Line(Vec<Option<f64>>);

/// As many as the line shows.
const LONGEST: usize = 60;

impl Line {
    pub fn add(&mut self, value: Option<f64>) {
        self.0.push(value);
        if self.0.len() > LONGEST {
            self.0.remove(0);
        }
    }

    pub fn last(&self) -> Option<f64> {
        self.0.last().copied().flatten()
    }

    /// Points from 0 to 1, from left to right and from bottom to top. Each part is
    /// a line of its own; between them nothing was known.
    pub fn parts(&self, kind: Kind) -> Vec<Vec<(f32, f32)>> {
        let known = self.0.iter().flatten().copied();
        let top = known.fold(kind.least_top(), f64::max);
        let count = self.0.len();
        let mut parts = vec![Vec::new()];
        for (i, value) in self.0.iter().enumerate() {
            let Some(value) = value else {
                parts.push(Vec::new());
                continue;
            };
            let x = 1. - (count - 1 - i) as f32 / (LONGEST - 1) as f32;
            let last = parts.last_mut().expect("there is always one");
            last.push((x, (value / top) as f32));
        }
        parts.retain(|part| !part.is_empty());
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_as_in_task_manager() {
        assert_eq!(bytes(349.4 * MB), "349 MB");
        assert_eq!(bytes(999.4 * MB), "999 MB");
        assert_eq!(bytes(1434. * MB), "1.4 GB");
    }

    #[test]
    fn small_percentages_have_a_decimal() {
        let all = [0., 0.04, 2.46, 9.94, 9.96, 12.7].map(percent);
        assert_eq!(all, ["0 %", "0.0 %", "2.5 %", "9.9 %", "10 %", "13 %"]);
    }

    #[test]
    fn clocks_only_have_hours_if_there_are_some() {
        let all = [8_900, 726_000, 3_723_000].map(clock);
        assert_eq!(all, ["0:08", "12:06", "1:02:03"]);
    }

    #[test]
    fn a_line_ends_at_the_right_and_has_gaps() {
        let mut line = Line::default();
        for value in [Some(8.), None, Some(4.), Some(2.)] {
            line.add(value);
        }
        let parts = line.parts(Kind::Cpu);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1], [(1. - 1. / 59., 0.5), (1., 0.25)]);
        for _ in 0..100 {
            line.add(Some(0.));
        }
        assert_eq!(line.parts(Kind::Cpu)[0].len(), LONGEST);
        assert_eq!(line.parts(Kind::Cpu)[0][0], (0., 0.));
    }
}
