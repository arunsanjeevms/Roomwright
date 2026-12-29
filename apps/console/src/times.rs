//! Times of the week the way a teacher types them.

use rw_policy::schedule::{DaySet, MinuteOfDay, Weekday, WeeklySchedule, WeeklyWindow};
use slint::{Model, ModelRc, VecModel};

use crate::ui::TimeRow;

/// A time of the week the way it is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedTime {
    /// From Monday to Sunday.
    pub days: [bool; 7],
    pub from: String,
    pub to: String,
}

impl Default for TypedTime {
    /// The mornings of a school week.
    fn default() -> Self {
        let days = [true, true, true, true, true, false, false];
        Self { days, from: "08:00".into(), to: "13:00".into() }
    }
}

impl TypedTime {
    fn of(window: &WeeklyWindow) -> Self {
        Self {
            days: Weekday::ALL.map(|day| window.days.contains(day)),
            from: window.start.to_string(),
            to: window.end.to_string(),
        }
    }

    fn read(&self) -> Result<WeeklyWindow, &'static str> {
        let days: DaySet = Weekday::ALL
            .into_iter()
            .zip(self.days)
            .filter(|(_, on)| *on)
            .map(|(day, _)| day)
            .collect();
        if days.is_empty() {
            return Err("Choose at least one day.");
        }
        let time = |text: &str| text.parse::<MinuteOfDay>();
        let (Ok(start), Ok(end)) = (time(&self.from), time(&self.to)) else {
            return Err("Type when it starts and ends, such as 08:30.");
        };
        if start == end && start.get() != 0 {
            return Err("It starts when it ends. For a whole day, type 00:00 twice.");
        }
        Ok(WeeklyWindow { days, start, end })
    }

    pub fn as_row(&self) -> TimeRow {
        TimeRow {
            days: ModelRc::new(VecModel::from(self.days.to_vec())),
            from: self.from.as_str().into(),
            to: self.to.as_str().into(),
        }
    }

    fn of_row(row: TimeRow) -> Self {
        let mut days = [false; 7];
        for (day, on) in days.iter_mut().zip(row.days.iter()) {
            *day = on;
        }
        Self { days, from: row.from.into(), to: row.to.into() }
    }
}

/// How a dialog shows these times. There is always one to fill in.
pub fn typed(schedule: Option<&WeeklySchedule>) -> Vec<TypedTime> {
    let windows = schedule.map(|schedule| schedule.windows.as_slice()).unwrap_or_default();
    let times: Vec<TypedTime> = windows.iter().map(TypedTime::of).collect();
    if times.is_empty() { vec![TypedTime::default()] } else { times }
}

/// What is in a dialog right now.
pub fn in_rows(rows: &VecModel<TimeRow>) -> Vec<TypedTime> {
    rows.iter().map(TypedTime::of_row).collect()
}

/// The times that were typed, or what is wrong with the first one that can't be read.
pub fn schedule(times: &[TypedTime]) -> Result<WeeklySchedule, String> {
    let several = times.len() > 1;
    let read = |(index, time): (usize, &TypedTime)| {
        time.read().map_err(|text| match several {
            true => format!("Time {}: {text}", index + 1),
            false => text.to_owned(),
        })
    };
    let windows = times.iter().enumerate().map(read).collect::<Result<_, _>>()?;
    Ok(WeeklySchedule { windows })
}
