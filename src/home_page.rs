//! Home, the page the app opens with.

use crate::app::App;
use crate::main_window::Main;
use crate::{Data, view};
use chrono::{Datelike, Days};
use tasksteady::day::week_start;
use tasksteady::{score, subjects};
use slint::{Global, ModelRc, VecModel};

impl App {
    pub fn fill_home(&self, main: &Main) -> rusqlite::Result<()> {
        let (db, today) = (&self.db, self.day.get());
        let data = Data::get(&main.window);
        let month = self.place.month.get();
        let (from, slots) = if month {
            (today.with_day(1).expect("every month has a first day"), today.num_days_in_month() as u32)
        } else {
            (week_start(today), 7)
        };
        let before = if month { view::moved(from, -1, 0) } else { from - Days::new(7) };
        // Also the runs need every day, and a year of them is read in less than a millisecond.
        let all = score::days(db, chrono::NaiveDate::MIN, today)?;
        let part = |a, b| all.iter().filter(|d| d.day >= a && d.day < b).copied().collect::<Vec<_>>();
        let names = month.then(|| (from.format("%B").to_string(), before.format("%B").to_string()));
        let names = names.as_ref().map(|(now, last)| (now.as_str(), last.as_str()));
        let (value, words) = view::steady_text(score::mean(&part(from, today)), score::mean(&part(before, from)), names);
        let steady = view::steady(&part(from - Days::new(6), today + Days::new(1)), from, slots, today, month);
        data.set_month(month);
        data.set_update_ask(tasksteady::settings::flag(db, "update_check")?.is_none());
        data.set_steady_value(value.into());
        data.set_steady_words(words.into());
        data.set_slots(steady.slots);
        data.set_points(ModelRc::new(VecModel::from(steady.points)));
        data.set_axis(ModelRc::new(VecModel::from(steady.axis)));
        data.set_steady_line(steady.line.into());
        data.set_steady_area(steady.area.into());
        data.set_steady_last(steady.last.into());

        let score = self.score.get();
        data.set_kept(score.kept as i32);
        data.set_planned(score.planned as i32);
        let (more, words) = view::plan_text(&score);
        data.set_plan_more(more.into());
        data.set_plan_words(words.into());
        crate::main_window::sync(&main.plan, view::plan_rows(db, today)?);

        let monday = week_start(today);
        let minutes = subjects::week(db, None, monday)?;
        data.set_week_focus(view::time_text(minutes.iter().sum()).into());
        data.set_week_bars(ModelRc::new(VecModel::from(view::bars(minutes, monday, today))));
        data.set_figures(ModelRc::new(VecModel::from(view::figures(db, &all, today)?)));
        Ok(())
    }
}
