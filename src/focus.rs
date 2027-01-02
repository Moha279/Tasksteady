use crate::db::{Day, Db};
use rusqlite::{OptionalExtension, Result, params};

/// A longer silence between two ticks means the computer slept.
const SLEEP_MS: i64 = 10_000;
const MIN_SECONDS: u32 = 60;

pub const MAX_MINUTES: u32 = 180;
pub const MAX_REST: u32 = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Length {
    /// Minutes to count down.
    Down(u32),
    /// A stopwatch.
    Up,
}

impl Length {
    /// 0 means counting up without an end.
    fn seconds(self) -> u32 {
        match self {
            Length::Down(minutes) => minutes * 60,
            Length::Up => 0,
        }
    }

    /// As it is kept in the settings: "55" or "up".
    pub fn stored(self) -> String {
        match self {
            Length::Down(minutes) => minutes.to_string(),
            Length::Up => "up".into(),
        }
    }

    pub fn read(text: &str) -> Option<Self> {
        if text == "up" {
            return Some(Length::Up);
        }
        text.parse().ok().filter(|m| (1..=MAX_MINUTES).contains(m)).map(Length::Down)
    }
}

/// The break after a session. 0 minutes means none.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rest {
    pub minutes: u32,
    /// Starts without a click.
    pub auto: bool,
}

impl Default for Rest {
    fn default() -> Self {
        Rest { minutes: 5, auto: false }
    }
}

impl Rest {
    /// As it is kept in the settings: "5 click" or "5 auto".
    pub fn stored(self) -> String {
        format!("{} {}", self.minutes, if self.auto { "auto" } else { "click" })
    }

    pub fn read(text: &str) -> Option<Self> {
        let (minutes, start) = text.split_once(' ')?;
        let minutes = minutes.parse().ok().filter(|m| *m <= MAX_REST)?;
        Some(Rest { minutes, auto: start == "auto" })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Idle,
    Running,
    Paused,
    /// The time is up.
    Finished,
    /// A session was stopped, and a break is suggested.
    Offer,
    Break,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Task(i64),
    Routine(i64),
    Free,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Target {
    pub source: Source,
    pub list_id: Option<i64>,
    /// The goal the time counts for. A session keeps it when its task gets another one later.
    pub goal_id: Option<i64>,
    pub title: String,
}

impl Target {
    /// A session for nothing in particular.
    pub fn plain() -> Self {
        Target { source: Source::Free, list_id: None, goal_id: None, title: "Focus".into() }
    }

    /// The same task, routine or subject, whatever it is called by now.
    pub fn same_as(&self, other: &Target) -> bool {
        self.source == other.source && (self.source != Source::Free || self.list_id == other.list_id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tick {
    Nothing,
    Checkpoint,
    TimeUp,
    BreakOver,
}

/// `started` and `ended` are Unix seconds; `seconds` leaves out pauses.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Session {
    pub row: Option<i64>,
    pub target: Target,
    pub started: i64,
    pub ended: i64,
    pub seconds: u32,
    pub note: String,
}

/// The timer counts on a clock that never jumps. A session is stored with the time on the user's clock,
/// which is `ahead_ms` further.
pub fn on_the_wall(s: Session, ahead_ms: i64) -> Session {
    let ahead = ahead_ms / 1000;
    Session { started: s.started + ahead, ended: s.ended + ahead, ..s }
}

/// Every `now` is milliseconds of a clock that only goes forward, close to Unix time.
pub struct Timer {
    length: Length,
    rest: Rest,
    phase: Phase,
    target: Option<Target>,
    row: Option<i64>,
    started: i64,
    /// Time of the last counted moment. It stands still while paused.
    last: i64,
    counted_ms: i64,
}

impl Timer {
    pub fn new(length: Length) -> Self {
        Timer { length, rest: Rest::default(), phase: Phase::Idle, target: None, row: None, started: 0, last: 0, counted_ms: 0 }
    }

    pub fn length(&self) -> Length {
        self.length
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// The next of the usual lengths, for the floating timer.
    pub fn cycle_length(&mut self) {
        self.set_length(match self.length {
            Length::Down(55) => Length::Down(25),
            Length::Down(25) => Length::Up,
            _ => Length::Down(55),
        });
    }

    /// Changes nothing while a session or a break is on. A session whose time is up is stored already.
    pub fn set_length(&mut self, length: Length) {
        if matches!(self.phase, Phase::Idle | Phase::Offer | Phase::Finished) {
            self.length = length;
            self.clear();
        }
    }

    pub fn rest(&self) -> Rest {
        self.rest
    }

    /// A break that is on keeps its length.
    pub fn set_rest(&mut self, rest: Rest) {
        if self.phase != Phase::Break {
            self.rest = rest;
        }
    }

    /// Gives the session on the clock to something else.
    pub fn set_target(&mut self, t: Target) {
        if self.target.is_some() {
            self.target = Some(t);
        }
    }

    /// Where the session on the clock is stored, if it already is.
    pub fn row(&self) -> Option<i64> {
        self.row
    }

    /// Starts on `t` and returns the session this interrupts, if it is long enough to keep.
    pub fn start(&mut self, t: Target, now: i64) -> Option<Session> {
        let interrupted = self.stop(now);
        self.clear();
        *self = Timer { phase: Phase::Running, target: Some(t), started: now, last: now, ..*self };
        interrupted
    }

    pub fn pause(&mut self, now: i64) {
        if self.phase == Phase::Running {
            self.count(now);
            self.phase = Phase::Paused;
        }
    }

    pub fn resume(&mut self, now: i64) {
        if self.phase == Phase::Paused {
            self.last = now;
            self.phase = Phase::Running;
        }
    }

    /// Called once a second while `Running` or `Break`.
    pub fn tick(&mut self, now: i64) -> Tick {
        match self.phase {
            Phase::Running => {
                if now - self.last > SLEEP_MS {
                    self.phase = Phase::Paused;
                    return Tick::Nothing;
                }
                let minutes = self.counted_ms / 60_000;
                self.count(now);
                let total = self.total_ms();
                if total > 0 && self.counted_ms >= total {
                    self.last -= self.counted_ms - total;
                    self.counted_ms = total;
                    self.phase = Phase::Finished;
                    Tick::TimeUp
                } else if self.counted_ms / 60_000 > minutes {
                    Tick::Checkpoint
                } else {
                    Tick::Nothing
                }
            }
            Phase::Break => {
                // A break goes on while the computer sleeps.
                self.counted_ms += (now - self.last).max(0);
                self.last = now;
                if self.counted_ms < self.total_ms() {
                    return Tick::Nothing;
                }
                self.clear();
                Tick::BreakOver
            }
            _ => Tick::Nothing,
        }
    }

    pub fn stop(&mut self, now: i64) -> Option<Session> {
        let session = self.session(now);
        self.clear();
        session
    }

    /// Stops for the user and thinks of the break. Without a session worth keeping there is none.
    pub fn finish(&mut self, now: i64) -> Option<Session> {
        let in_time = matches!(self.phase, Phase::Running | Phase::Paused);
        let session = self.stop(now);
        if in_time && session.is_some() && self.rest.minutes > 0 {
            // Nothing else ends a stopwatch. A Pomodoro that is stopped early was interrupted.
            if self.rest.auto && self.length == Length::Up { self.start_break(now) } else { self.phase = Phase::Offer }
        }
        session
    }

    /// Starts the break after the time was up, if the user wants that. Save the session first.
    pub fn rest_by_itself(&mut self, now: i64) -> bool {
        if self.rest.auto && self.phase == Phase::Finished {
            self.start_break(now);
        }
        self.phase == Phase::Break
    }

    /// The session so far. None while there is nothing worth keeping.
    pub fn session(&self, now: i64) -> Option<Session> {
        if matches!(self.phase, Phase::Idle | Phase::Offer | Phase::Break) {
            return None;
        }
        let extra = self.uncounted(now);
        let seconds = ((self.counted_ms + extra) / 1000) as u32;
        (seconds >= MIN_SECONDS).then(|| Session {
            row: self.row,
            target: self.target.clone().expect("a session has a target"),
            started: self.started / 1000,
            ended: (self.last + extra) / 1000,
            seconds,
            note: String::new(),
        })
    }

    /// Remembers the stored row, so later saves update it.
    pub fn saved_as(&mut self, row: i64) {
        self.row = Some(row);
    }

    pub fn start_break(&mut self, now: i64) {
        if self.rest.minutes > 0 && matches!(self.phase, Phase::Idle | Phase::Offer | Phase::Finished) {
            self.clear();
            self.phase = Phase::Break;
            self.last = now;
        }
    }

    pub fn shown_seconds(&self, now: i64) -> u32 {
        let counted = (self.counted_ms + self.uncounted(now)) / 1000;
        let total = self.total_ms() / 1000;
        if total == 0 { counted as u32 } else { (total - counted).max(0) as u32 }
    }

    pub fn progress(&self, now: i64) -> f32 {
        let total = self.total_ms();
        if total == 0 {
            return 0.0;
        }
        ((self.counted_ms + self.uncounted(now)) as f32 / total as f32).min(1.0)
    }

    /// What the Focus page shows: state, seconds, and the filled part of the ring. When the time is up,
    /// the page is at the break already, or back at the start if no break is wanted.
    pub fn page(&self, now: i64) -> (Phase, u32, f32) {
        let seconds = self.shown_seconds(now);
        match self.phase {
            Phase::Finished | Phase::Offer if self.rest.minutes == 0 => (Phase::Idle, self.length.seconds(), 0.0),
            Phase::Finished | Phase::Offer => (Phase::Offer, self.rest.minutes * 60, 1.0),
            Phase::Break => (Phase::Break, seconds, 1.0 - self.progress(now)),
            // A round of the stopwatch is an hour.
            phase if self.length == Length::Up => (phase, seconds, (seconds % 3600) as f32 / 3600.0),
            phase => (phase, seconds, self.progress(now)),
        }
    }

    fn total_ms(&self) -> i64 {
        let resting = matches!(self.phase, Phase::Break | Phase::Offer);
        let seconds = if resting { self.rest.minutes * 60 } else { self.length.seconds() };
        seconds as i64 * 1000
    }

    fn count(&mut self, now: i64) {
        self.counted_ms += self.uncounted(now);
        self.last = now;
    }

    /// Milliseconds since the last tick, or 0 after sleep or a clock change.
    fn uncounted(&self, now: i64) -> i64 {
        let gap = now - self.last;
        if self.phase == Phase::Running && (0..=SLEEP_MS).contains(&gap) { gap } else { 0 }
    }

    fn clear(&mut self) {
        *self = Timer { rest: self.rest, ..Timer::new(self.length) };
    }
}

/// The task and the routine of a session.
fn ids(t: &Target) -> (Option<i64>, Option<i64>) {
    match t.source {
        Source::Task(id) => (Some(id), None),
        Source::Routine(id) => (None, Some(id)),
        Source::Free => (None, None),
    }
}

/// Gives a stored session to something else.
pub fn assign(db: &Db, row: i64, t: &Target) -> Result<()> {
    let (task, routine) = ids(t);
    db.conn.execute(
        "UPDATE session SET title = ?2, task_id = (SELECT id FROM task WHERE id = ?3),
             routine_id = (SELECT id FROM routine WHERE id = ?4), list_id = (SELECT id FROM list WHERE id = ?5),
             goal_id = (SELECT id FROM goal WHERE id = ?6)
         WHERE id = ?1",
        params![row, t.title, task, routine, t.list_id, t.goal_id],
    )?;
    Ok(())
}

/// Inserts the session, or updates the end and the length in the row it was saved in before.
pub fn save(db: &Db, s: &Session, day: Day) -> Result<i64> {
    if let Some(row) = s.row {
        let updated = db.conn.execute(
            "UPDATE session SET ended = ?2, seconds = ?3 WHERE id = ?1",
            params![row, s.ended, s.seconds],
        )?;
        if updated > 0 {
            return Ok(row);
        }
    }
    let (task, routine) = ids(&s.target);
    // The lookups give NULL when the task, routine, list or goal was removed while the timer ran.
    db.conn.execute(
        "INSERT INTO session(day, title, task_id, routine_id, list_id, started, ended, seconds, note, goal_id)
         VALUES(?1, ?2, (SELECT id FROM task WHERE id = ?3), (SELECT id FROM routine WHERE id = ?4),
                (SELECT id FROM list WHERE id = ?5), ?6, ?7, ?8, ?9,
                (SELECT id FROM goal WHERE id = ?10))",
        params![day, s.target.title, task, routine, s.target.list_id, s.started, s.ended, s.seconds, s.note, s.target.goal_id],
    )?;
    Ok(db.conn.last_insert_rowid())
}

pub fn set_note(db: &Db, row: i64, note: &str) -> Result<()> {
    // Pasted text brings Windows line ends.
    let note = note.replace('\r', "");
    db.conn.execute("UPDATE session SET note = ?2 WHERE id = ?1", params![row, note])?;
    Ok(())
}

/// Returns the deleted session and its day. `save` puts it back.
pub fn delete(db: &Db, row: i64) -> Result<Option<(Session, Day)>> {
    let day = db.conn.query_row("SELECT day FROM session WHERE id = ?1", [row], |r| r.get(0)).optional()?;
    let Some(day) = day else { return Ok(None) };
    let gone = sessions_on(db, day)?.into_iter().find(|s| s.row == Some(row));
    db.conn.execute("DELETE FROM session WHERE id = ?1", [row])?;
    Ok(gone.map(|s| (Session { row: None, ..s }, day)))
}

pub fn sessions_on(db: &Db, day: Day) -> Result<Vec<Session>> {
    let mut query = db.conn.prepare_cached(
        "SELECT id, task_id, routine_id, list_id, title, started, ended, seconds, note, goal_id
         FROM session WHERE day = ?1 ORDER BY started, id",
    )?;
    let rows = query.query_map([day], |r| {
        let source = match (r.get(1)?, r.get(2)?) {
            (Some(id), _) => Source::Task(id),
            (_, Some(id)) => Source::Routine(id),
            _ => Source::Free,
        };
        Ok(Session {
            row: r.get(0)?,
            target: Target { source, list_id: r.get(3)?, goal_id: r.get(9)?, title: r.get(4)? },
            started: r.get(5)?,
            ended: r.get(6)?,
            seconds: r.get(7)?,
            note: r.get(8)?,
        })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, goals};

    const S: i64 = 1000;
    const T0: i64 = 1_802_000_000_000;

    fn free() -> Target {
        Target { source: Source::Free, list_id: None, goal_id: None, title: "Focus".into() }
    }

    /// Ticks once a second for `seconds` and returns everything but `Nothing`.
    fn run(t: &mut Timer, now: &mut i64, seconds: i64) -> Vec<Tick> {
        let mut seen = Vec::new();
        for _ in 0..seconds {
            *now += S;
            let tick = t.tick(*now);
            if tick != Tick::Nothing {
                seen.push(tick);
            }
        }
        seen
    }

    fn started(length: Length) -> (Timer, i64) {
        let mut t = Timer::new(length);
        assert!(t.start(free(), T0).is_none());
        (t, T0)
    }

    #[test]
    fn counts_down_from_55() {
        let (mut t, mut now) = started(Length::Down(55));
        assert_eq!(t.shown_seconds(now), 3300);
        run(&mut t, &mut now, 10);
        assert_eq!(t.shown_seconds(now), 3290);
        assert!((t.progress(now) - 10.0 / 3300.0).abs() < 1e-6);
    }

    #[test]
    fn a_session_is_stored_with_the_time_on_the_users_clock() {
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        let s = on_the_wall(t.stop(now).unwrap(), -3600 * S);
        assert_eq!((s.started, s.ended, s.seconds), (T0 / S - 3600, now / S - 3600, 60));
    }

    #[test]
    fn length_changes_only_while_idle() {
        let mut t = Timer::new(Length::Down(55));
        let mut shown = Vec::new();
        for _ in 0..3 {
            t.cycle_length();
            shown.push(t.shown_seconds(T0));
        }
        assert_eq!(shown, [1500, 0, 3300]);
        t.start(free(), T0);
        t.cycle_length();
        assert_eq!(t.shown_seconds(T0), 3300);
    }

    #[test]
    fn pause_is_not_counted() {
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        t.pause(now);
        let paused_at = now;
        now += 300 * S;
        assert_eq!(t.session(now).unwrap().ended, paused_at / S);
        t.resume(now);
        run(&mut t, &mut now, 60);
        let s = t.stop(now).unwrap();
        assert_eq!((s.seconds, s.started, s.ended), (120, T0 / S, now / S));
        assert_eq!(t.phase(), Phase::Idle);
    }

    #[test]
    fn sleep_counts_as_pause() {
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        let slept_at = now;
        now += 3600 * S;
        t.tick(now);
        assert_eq!(t.phase(), Phase::Paused);
        let s = t.stop(now).unwrap();
        assert_eq!((s.seconds, s.ended), (60, slept_at / S));
    }

    #[test]
    fn stop_right_after_sleep_adds_nothing() {
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        assert_eq!(t.stop(now + 3600 * S).unwrap().seconds, 60);
    }

    #[test]
    fn clock_moving_back_adds_nothing() {
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        now -= 3600 * S;
        t.tick(now);
        assert_eq!((t.phase(), t.shown_seconds(now)), (Phase::Running, 3240));
        run(&mut t, &mut now, 5);
        assert_eq!(t.shown_seconds(now), 3235);
    }

    #[test]
    fn time_up_once() {
        let (mut t, mut now) = started(Length::Down(55));
        let seen = run(&mut t, &mut now, 3300);
        assert_eq!(seen.iter().filter(|x| **x == Tick::TimeUp).count(), 1);
        assert_eq!(seen.last(), Some(&Tick::TimeUp));
        assert_eq!(t.phase(), Phase::Finished);
        assert_eq!(run(&mut t, &mut now, 120), []);
        let s = t.stop(now).unwrap();
        assert_eq!((s.seconds, s.ended), (3300, T0 / S + 3300));
    }

    #[test]
    fn short_session_is_dropped() {
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 59);
        assert!(t.stop(now).is_none());
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        assert_eq!(t.stop(now).unwrap().seconds, 60);
    }

    #[test]
    fn checkpoint_every_minute() {
        let (mut t, mut now) = started(Length::Up);
        assert_eq!(run(&mut t, &mut now, 180), [Tick::Checkpoint; 3]);
    }

    #[test]
    fn switching_returns_old_session() {
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 90);
        let next = Target { source: Source::Task(7), list_id: None, goal_id: None, title: "Study".into() };
        let old = t.start(next, now).unwrap();
        assert_eq!((old.target.title.as_str(), old.seconds), ("Focus", 90));
        assert_eq!(t.shown_seconds(now), 3300);
        run(&mut t, &mut now, 60);
        assert_eq!(t.stop(now).unwrap().target.source, Source::Task(7));
    }

    #[test]
    fn count_up_never_ends() {
        let (mut t, mut now) = started(Length::Up);
        let seen = run(&mut t, &mut now, 7200);
        assert!(seen.iter().all(|x| *x == Tick::Checkpoint));
        assert_eq!((t.shown_seconds(now), t.progress(now)), (7200, 0.0));
    }

    fn resting(length: Length, minutes: u32, auto: bool) -> (Timer, i64) {
        let (mut t, now) = started(length);
        t.set_rest(Rest { minutes, auto });
        (t, now)
    }

    #[test]
    fn own_length_and_break() {
        let mut t = Timer::new(Length::Down(55));
        t.set_length(Length::Down(40));
        assert_eq!(t.shown_seconds(T0), 2400);
        t.start(free(), T0);
        t.set_length(Length::Down(10));
        assert_eq!(t.length(), Length::Down(40), "a running session keeps its length");
        for (text, length) in [("55", Some(Length::Down(55))), ("up", Some(Length::Up)), ("0", None), ("181", None), ("x", None)] {
            assert_eq!(Length::read(text), length);
        }
        assert_eq!(Length::read(&Length::Down(7).stored()), Some(Length::Down(7)));
        let rest = Rest { minutes: 10, auto: true };
        assert_eq!(Rest::read(&rest.stored()), Some(rest));
        assert_eq!(Rest::read("61 auto"), None);
        assert_eq!(Rest::default(), Rest { minutes: 5, auto: false });
    }

    #[test]
    fn time_up_waits_for_the_click() {
        let (mut t, mut now) = resting(Length::Down(25), 5, false);
        run(&mut t, &mut now, 1500);
        assert!(!t.rest_by_itself(now));
        assert_eq!(t.phase(), Phase::Finished);
        t.start_break(now);
        assert_eq!((t.phase(), t.shown_seconds(now)), (Phase::Break, 300));
        assert!(t.session(now).is_none(), "breaks are not logged");
        assert_eq!(run(&mut t, &mut now, 300), [Tick::BreakOver]);
        assert_eq!((t.phase(), t.rest().minutes, t.shown_seconds(now)), (Phase::Idle, 5, 1500));
    }

    #[test]
    fn break_starts_by_itself_only_when_chosen() {
        let (mut t, mut now) = resting(Length::Down(25), 10, true);
        assert!(!t.rest_by_itself(now), "not while the session runs");
        run(&mut t, &mut now, 1500);
        assert!(t.rest_by_itself(now));
        assert_eq!((t.phase(), t.shown_seconds(now)), (Phase::Break, 600));
        let (mut t, mut now) = resting(Length::Up, 10, true);
        run(&mut t, &mut now, 90);
        assert_eq!(t.finish(now).unwrap().seconds, 90);
        assert_eq!(t.phase(), Phase::Break, "a stopwatch has no other end");
    }

    #[test]
    fn stopping_offers_the_break() {
        for (length, auto) in [(Length::Down(25), false), (Length::Down(25), true), (Length::Up, false)] {
            let (mut t, mut now) = resting(length, 5, auto);
            run(&mut t, &mut now, 90);
            assert!(t.finish(now).is_some());
            assert_eq!((t.phase(), t.shown_seconds(now)), (Phase::Offer, 300));
            assert!(t.finish(now).is_none());
            assert_eq!(t.phase(), Phase::Idle, "skipped");
        }
    }

    #[test]
    fn no_break_when_off_or_nothing_was_saved() {
        let (mut t, mut now) = resting(Length::Down(25), 0, true);
        run(&mut t, &mut now, 90);
        assert!(t.finish(now).is_some());
        assert_eq!(t.phase(), Phase::Idle);
        let (mut t, mut now) = resting(Length::Down(25), 0, true);
        run(&mut t, &mut now, 1500);
        assert!(!t.rest_by_itself(now));
        t.start_break(now);
        assert_eq!(t.phase(), Phase::Finished);
        let (mut t, mut now) = resting(Length::Down(25), 5, false);
        run(&mut t, &mut now, 30);
        assert!(t.finish(now).is_none());
        assert_eq!(t.phase(), Phase::Idle);
    }

    #[test]
    fn done_after_the_time_is_up_offers_no_second_break() {
        let (mut t, mut now) = resting(Length::Down(25), 5, false);
        run(&mut t, &mut now, 1500);
        assert_eq!(t.finish(now).unwrap().seconds, 1500);
        assert_eq!(t.phase(), Phase::Idle);
    }

    #[test]
    fn assign_moves_a_stored_session() {
        let db = db::open_memory();
        let day = db::Day::from_ymd_opt(2027, 2, 11).unwrap();
        let math = crate::tasks::add_list(&db, "Math").unwrap();
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        let row = save(&db, &t.session(now).unwrap(), day).unwrap();
        t.saved_as(row);
        let math = Target { source: Source::Free, list_id: Some(math), goal_id: None, title: "Math".into() };
        t.set_target(math.clone());
        assign(&db, t.row().unwrap(), &math).unwrap();
        assert_eq!(sessions_on(&db, day).unwrap()[0].target, math);
        assert_eq!(t.stop(now).unwrap().target, math);
        // The list is deleted while a session on it runs.
        crate::tasks::delete_list(&db, 1).unwrap();
        assign(&db, row, &math).unwrap();
        assert_eq!(sessions_on(&db, day).unwrap()[0].target.list_id, None);
    }

    #[test]
    fn a_session_keeps_its_goal() {
        let db = db::open_memory();
        let day = db::Day::from_ymd_opt(2027, 2, 11).unwrap();
        let q = crate::day::Quarter { year: 2027, q: 1 };
        let ids = ["Run", "Read"].map(|title| goals::add(&db, title, q, None).unwrap());
        let on = |goal| Target { goal_id: Some(goal), ..free() };
        let goal_of = |row: i64| sessions_on(&db, day).unwrap().into_iter().find(|s| s.row == Some(row)).unwrap().target.goal_id;
        let (mut t, mut now) = started(Length::Down(55));
        t.set_target(on(ids[0]));
        run(&mut t, &mut now, 60);
        let row = save(&db, &t.session(now).unwrap(), day).unwrap();
        assert_eq!(goal_of(row), Some(ids[0]));
        let (gone, _) = delete(&db, row).unwrap().unwrap();
        let row = save(&db, &gone, day).unwrap();
        assert_eq!(goal_of(row), Some(ids[0]), "put back");
        assign(&db, row, &on(ids[1])).unwrap();
        assert_eq!(goal_of(row), Some(ids[1]));
        assign(&db, row, &free()).unwrap();
        assert_eq!(goal_of(row), None);
        // The goal is deleted while the timer runs.
        goals::delete(&db, ids[0]).unwrap();
        let row = save(&db, &gone, day).unwrap();
        assert_eq!(goal_of(row), None);
    }

    #[test]
    fn same_target() {
        let at = |source, list_id| Target { source, list_id, goal_id: None, title: "any".into() };
        assert!(Target::plain().same_as(&at(Source::Free, None)));
        assert!(!Target::plain().same_as(&at(Source::Free, Some(1))));
        assert!(at(Source::Task(1), None).same_as(&at(Source::Task(1), Some(2))), "a task may change its list");
    }

    #[test]
    fn save_twice_updates_one_row() {
        let db = db::open_memory();
        let day = db::Day::from_ymd_opt(2027, 2, 11).unwrap();
        let (mut t, mut now) = started(Length::Down(55));
        run(&mut t, &mut now, 60);
        let id = save(&db, &t.session(now).unwrap(), day).unwrap();
        t.saved_as(id);
        run(&mut t, &mut now, 60);
        assert_eq!(save(&db, &t.stop(now).unwrap(), day).unwrap(), id);
        let all = sessions_on(&db, day).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].row, all[0].seconds, all[0].ended), (Some(id), 120, now / S));
    }

    #[test]
    fn session_of_a_removed_task_keeps_its_name() {
        let db = db::open_memory();
        let day = db::Day::from_ymd_opt(2027, 2, 11).unwrap();
        let mut t = Timer::new(Length::Down(55));
        t.start(Target { source: Source::Task(99), list_id: Some(5), goal_id: None, title: "Gone".into() }, T0);
        let mut now = T0;
        run(&mut t, &mut now, 60);
        save(&db, &t.stop(now).unwrap(), day).unwrap();
        let all = sessions_on(&db, day).unwrap();
        assert_eq!((all[0].target.title.as_str(), all[0].target.source), ("Gone", Source::Free));
    }

    #[test]
    fn the_page_goes_on_to_the_break_when_the_time_is_up() {
        let (mut t, mut now) = started(Length::Down(1));
        t.set_rest(Rest { minutes: 5, auto: false });
        run(&mut t, &mut now, 15);
        assert_eq!(t.page(now), (Phase::Running, 45, 0.25));
        run(&mut t, &mut now, 45);
        assert_eq!((t.phase(), t.page(now)), (Phase::Finished, (Phase::Offer, 300, 1.0)));
        t.set_rest(Rest { minutes: 0, auto: false });
        assert_eq!(t.page(now), (Phase::Idle, 60, 0.0), "without a break it is at the start again");
        t.set_length(Length::Down(25));
        assert_eq!((t.phase(), t.page(now)), (Phase::Idle, (Phase::Idle, 1500, 0.0)));
        t.set_rest(Rest { minutes: 1, auto: false });
        t.start_break(now);
        run(&mut t, &mut now, 15);
        assert_eq!(t.page(now), (Phase::Break, 45, 0.75), "the ring empties");
    }

    #[test]
    fn the_ring_of_the_stopwatch_goes_round_once_an_hour() {
        let (mut t, mut now) = started(Length::Up);
        run(&mut t, &mut now, 4500);
        assert_eq!(t.page(now), (Phase::Running, 4500, 0.25));
    }

    #[test]
    fn a_deleted_session_comes_back_with_its_note() {
        let db = db::open_memory();
        let day = "2027-02-10".parse().unwrap();
        let s = Session { row: None, target: free(), started: 100, ended: 1700, seconds: 1500, note: String::new() };
        let row = save(&db, &s, day).unwrap();
        set_note(&db, row, "Chapter 4").unwrap();
        // The clock goes on saving the session it runs on.
        save(&db, &Session { row: Some(row), seconds: 1560, ..s.clone() }, day).unwrap();
        let (gone, from) = delete(&db, row).unwrap().unwrap();
        assert_eq!((gone.note.as_str(), gone.seconds, from), ("Chapter 4", 1560, day));
        assert!(sessions_on(&db, day).unwrap().is_empty());
        assert!(delete(&db, row).unwrap().is_none(), "it is gone already");
        let back = save(&db, &gone, from).unwrap();
        assert_eq!(sessions_on(&db, day).unwrap(), [Session { row: Some(back), ..gone }]);
    }

    #[test]
    fn save_with_missing_row_inserts_new_row() {
        let db = db::open_memory();
        let day = db::Day::from_ymd_opt(2027, 2, 11).unwrap();
        let s = Session { row: None, target: free(), started: 100, ended: 160, seconds: 60, note: "kept".into() };
        let first = save(&db, &s, day).unwrap();
        let other = save(&db, &s, day).unwrap();
        delete(&db, first).unwrap();
        let updated = Session { row: Some(first), ended: 220, seconds: 120, ..s };
        let reinserted = save(&db, &updated, day).unwrap();
        assert_ne!(reinserted, first);
        assert!(reinserted > other);
        let all = sessions_on(&db, day).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1], Session { row: Some(reinserted), ..updated });
    }

    #[test]
    fn set_note_strips_carriage_returns() {
        let db = db::open_memory();
        let day = db::Day::from_ymd_opt(2027, 2, 11).unwrap();
        let s = Session { row: None, target: free(), started: 100, ended: 160, seconds: 60, note: String::new() };
        let row = save(&db, &s, day).unwrap();
        set_note(&db, row, "line 1\r\nline 2\rline 3\nline 4").unwrap();
        assert_eq!(sessions_on(&db, day).unwrap()[0].note, "line 1\nline 2line 3\nline 4");
    }
}
