//! Review: one page per week.

use crate::app::{App, on};
use crate::main_window::{Main, sync};
use crate::{Act, Data, Figure, Form, FormKind, TodayGoal, view};
use chrono::{Datelike, Days, TimeDelta};
use tasksteady::day::{Day, week_start};
use tasksteady::goals::{self, Goal};
use tasksteady::review::{self, Progress, Week};
use slint::{Global, ModelRc, VecModel};
use std::rc::Rc;

fn count(n: u32, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// What moved a goal: "2 tasks, 4:20 focus".
fn progress_words(p: &Progress) -> String {
    let parts = [
        p.reached.then(|| "Reached".to_string()),
        (p.tasks > 0).then(|| count(p.tasks, "task")),
        (p.routines > 0).then(|| count(p.routines, "routine day")),
        (p.pages > 0).then(|| count(p.pages, "page")),
        (p.minutes > 0).then(|| format!("{} focus", view::hours(p.minutes))),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// "21 to 27 December"
fn dates(monday: Day) -> String {
    let sunday = monday + Days::new(6);
    let from = monday.format(if monday.month() == sunday.month() { "%-d" } else { "%-d %B" });
    format!("{from} to {}", sunday.format("%-d %B"))
}

fn figures(week: &Week) -> Vec<Figure> {
    let figure = |value: String, words: &str| Figure { value: value.into(), unit: "".into(), words: words.into() };
    let one = |n: u32, one: &'static str, more: &'static str| figure(n.to_string(), if n == 1 { one } else { more });
    vec![
        one(week.good, "good day", "good days"),
        figure(view::time_text(week.minutes), "focus"),
        one(week.tasks, "task done", "tasks done"),
        one(week.pages, "page read", "pages read"),
    ]
}

fn row(goal: &Goal, words: String) -> TodayGoal {
    TodayGoal { id: goal.id as i32, title: (&goal.title).into(), words: words.into(), tint: goal.color as i32, ..Default::default() }
}

impl App {
    pub fn fill_review(&self, main: &Main) -> rusqlite::Result<()> {
        let (db, today) = (&self.db, self.day.get());
        let data = Data::get(&main.window);
        let this = week_start(today);
        let monday = self.place.review.get().unwrap_or(this);
        let now = monday == this;
        data.set_review_now(now);
        data.set_review_earlier(review::first_week(db)?.is_some_and(|first| first < monday));
        data.set_review_title(if now { "This week" } else if monday + Days::new(7) == this { "Last week" } else { "Week" }.into());
        data.set_review_dates(dates(monday).into());
        data.set_review_figures(ModelRc::new(VecModel::from(figures(&review::week(db, monday)?))));
        let moved: Vec<_> = review::progress(db, monday)?.iter().map(|p| row(&p.goal, progress_words(p))).collect();
        // Nobody knows which goals a past week had already, so only this week names those that did not move.
        let still = if now { review::still(db, today)? } else { Vec::new() };
        data.set_review_empty(if !moved.is_empty() || !still.is_empty() {
            "".into()
        } else if goals::all(db)?.is_empty() {
            "No goals yet.".into()
        } else if now {
            "No open goals for this quarter.".into()
        } else {
            "No progress on goals that week.".into()
        });
        sync(&main.review_progress, moved);
        sync(&main.review_still, still.iter().map(|g| row(g, String::new())).collect());
        sync(&main.week_goals, if now { view::week_goal_rows(db, today)? } else { view::check_rows(review::reached(db, monday)?) });
        // While it is on screen, the page has the newest text.
        let week = monday.to_string();
        if data.get_review_week() != week {
            let (worked, change) = review::notes(db, monday)?;
            data.set_review_worked(worked.into());
            data.set_review_change(change.into());
            data.set_review_week(week.into());
        }
        Ok(())
    }

    pub fn connect_review(self: &Rc<Self>, act: &Act) {
        on!(self, act, on_turn_review, |app, by| app.turn_review(by));
        on!(self, act, on_review_typed, |app, week, worked, change| {
            if let Ok(monday) = week.parse() {
                app.check(review::set_notes(&app.db, monday, &worked, &change));
            }
        });
        on!(self, act, on_add_step, |app, goal| {
            app.open_form(FormKind::Task, 0, 0);
            if let Some(main) = &*app.main.borrow() {
                Form::get(&main.window).set_goal(main.goal_choice(goal as i64));
            }
        });
    }

    fn turn_review(self: &Rc<Self>, by: i32) {
        let this = week_start(self.day.get());
        let first = self.check(review::first_week(&self.db)).flatten().unwrap_or(this).min(this);
        let to = self.place.review.get().unwrap_or(this) + TimeDelta::weeks(by as i64);
        self.place.review.set(Some(to.clamp(first, this)).filter(|to| *to != this));
        self.refresh_main();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_moved_a_goal_in_words() {
        let goal = Goal { id: 1, title: "Sail".into(), quarter: tasksteady::day::Quarter { year: 2027, q: 1 }, book_id: None, done_day: None, color: 0 };
        let words = |tasks, routines, pages, minutes, reached| progress_words(&Progress { goal: goal.clone(), tasks, routines, pages, minutes, reached });
        assert_eq!(words(2, 3, 0, 260, false), "2 tasks, 3 routine days, 4:20 focus");
        assert_eq!(words(1, 1, 1, 5, false), "1 task, 1 routine day, 1 page, 0:05 focus");
        assert_eq!(words(0, 0, 38, 0, false), "38 pages");
        assert_eq!(words(0, 0, 0, 0, true), "Reached");
        assert_eq!(words(1, 0, 0, 0, true), "Reached, 1 task");
    }

    #[test]
    fn dates_of_a_week() {
        let dates = |y, m, d| dates(Day::from_ymd_opt(y, m, d).unwrap());
        assert_eq!(dates(2026, 12, 21), "21 to 27 December");
        assert_eq!(dates(2026, 11, 30), "30 November to 6 December");
        assert_eq!(dates(2026, 12, 28), "28 December to 3 January");
    }
}
