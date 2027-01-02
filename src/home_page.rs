//! Home, the page the app opens with.

use crate::app::App;
use crate::main_window::{Main, sync};
use crate::{Data, view};
use chrono::Days;
use tasksteady::day::{Quarter, week_start};
use tasksteady::{goals, score, subjects};
use slint::{Global, ModelRc, VecModel};

impl App {
    pub fn fill_home(&self, main: &Main) -> rusqlite::Result<()> {
        let (db, today) = (&self.db, self.day.get());
        let data = Data::get(&main.window);
        let month = self.place.month.get();
        // Also the runs need every day, and a year of them is read in less than a millisecond.
        let all = score::days(db, chrono::NaiveDate::MIN, today)?;
        let monday = week_start(today);
        let minutes = subjects::week(db, None, monday)?;
        let (days, (bold, words)) = if month {
            let from = monday - Days::new(28);
            (view::home_days(&all, &[], from, 35, today), view::weeks_text(&all, from))
        } else {
            (view::home_days(&all, &minutes, monday, 7, today), view::week_text(&all, today))
        };
        data.set_month(month);
        data.set_update_ask(tasksteady::settings::flag(db, "update_check")?.is_none());
        data.set_weekday(view::weekday(today));
        data.set_home_bold(bold.into());
        data.set_home_words(words.into());
        data.set_planned(self.score.get().planned as i32);
        sync(&main.home_days, days);
        sync(&main.plan, view::next_rows(db, today)?);
        sync(&main.home_goals, view::home_goals(db, today)?);
        let none = goals::in_quarter(db, Quarter::of(today))?.is_empty();
        data.set_home_goals_words(if none { "No goals for this quarter yet." } else { "All goals for this quarter are reached." }.into());
        data.set_figures(ModelRc::new(VecModel::from(view::figures(db, &all, minutes.iter().sum(), today)?)));
        Ok(())
    }
}
