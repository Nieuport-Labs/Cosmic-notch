// SPDX-License-Identifier: GPL-3.0-only

//! The timer tab: a stopwatch, a timer and alarms; and how they show in the
//! compact island while they run or ring.

use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use cosmic::app::Task;
use cosmic::iced::{Alignment, Length, Subscription};
use cosmic::widget::{self, button, container};
use cosmic::Element;

use super::view::{
    accent_text, chip_class, form_button, island_button, island_button_sized, plate_style, secondary_text,
};
use super::{ALARMS_KEY, Island, Message as AppMessage, Tab, delayed};
use crate::fl;
use crate::icons;
use crate::island::fade::faded;
use crate::island::font;
use crate::modules::timers::{self, Alarms, Countdown, Stopwatch};

/// Size of the big digits on the tab.
const DIGITS: f32 = 38.0;
/// How long an alarm waits when snoozed.
const SNOOZE: Duration = Duration::from_secs(5 * 60);
/// Timer presets, in minutes.
const PRESETS: [u64; 6] = [1, 3, 5, 10, 15, 30];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    Stopwatch,
    #[default]
    Timer,
    Alarms,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ringing {
    Timer,
    Alarm(u64),
}

#[derive(Debug, Default)]
pub struct Timers {
    pub stopwatch: Stopwatch,
    pub countdown: Countdown,
    pub alarms: Alarms,
    pub page: Page,
    /// The timer's own time being typed.
    countdown_input: String,
    /// A new alarm's time being typed.
    alarm_input: String,
    /// What rings, since when.
    pub ringing: Option<(Ringing, Instant)>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Page(Page),
    StopwatchToggle,
    StopwatchLap,
    StopwatchReset,
    CountdownToggle,
    CountdownReset,
    CountdownPreset(u64),
    CountdownInput(String),
    CountdownSubmit,
    AddMinute,
    AlarmInput(String),
    AlarmAdd,
    AlarmToggle(u64, bool),
    AlarmDay(u64, u8),
    AlarmRemove(u64),
    /// Stop what rings.
    Dismiss,
    /// The alarm again in a few minutes.
    Snooze,
}

impl Island {
    pub(super) fn update_timer(&mut self, message: Message) -> Task<AppMessage> {
        let now = Instant::now();
        let timers = &mut self.timers;
        match message {
            Message::Page(page) => timers.page = page,
            Message::StopwatchToggle => timers.stopwatch.toggle(now),
            Message::StopwatchLap => timers.stopwatch.lap(now),
            Message::StopwatchReset => timers.stopwatch.reset(),
            Message::CountdownToggle => timers.countdown.toggle(now),
            Message::CountdownReset => timers.countdown.reset(),
            Message::CountdownPreset(minutes) => {
                timers.countdown.set(Duration::from_secs(minutes * 60));
                timers.countdown.toggle(now);
            }
            Message::CountdownInput(text) => timers.countdown_input = text,
            Message::CountdownSubmit => {
                if let Some(time) = timers::parse_duration(&timers.countdown_input) {
                    timers.countdown.set(time);
                    timers.countdown.toggle(now);
                    timers.countdown_input.clear();
                }
            }
            Message::AddMinute => {
                if timers.ringing.is_some_and(|(r, _)| r == Ringing::Timer) {
                    timers.ringing = None;
                }
                timers.countdown.add_minute(now);
            }
            Message::AlarmInput(text) => timers.alarm_input = text,
            Message::AlarmAdd => {
                if let Some((hour, minute)) = timers::parse_time(&timers.alarm_input) {
                    timers.alarms.add(hour, minute);
                    timers.alarm_input.clear();
                    self.save_alarms();
                }
            }
            Message::AlarmToggle(id, enabled) => {
                if let Some(alarm) = timers.alarms.get_mut(id) {
                    alarm.enabled = enabled;
                    self.save_alarms();
                }
            }
            Message::AlarmDay(id, day) => {
                if let Some(alarm) = timers.alarms.get_mut(id) {
                    match alarm.days.iter().position(|d| *d == day) {
                        Some(i) => {
                            alarm.days.remove(i);
                        }
                        None => alarm.days.push(day),
                    }
                    alarm.days.sort_unstable();
                    alarm.enabled = true;
                    self.save_alarms();
                }
            }
            Message::AlarmRemove(id) => {
                timers.alarms.remove(id);
                self.save_alarms();
            }
            Message::Dismiss => {
                if timers.ringing.take().is_some_and(|(r, _)| r == Ringing::Timer) {
                    timers.countdown.reset();
                }
            }
            Message::Snooze => {
                if let Some((Ringing::Alarm(id), _)) = timers.ringing.take() {
                    self.restart_compact_content();
                    return delayed(SNOOZE, AppMessage::AlarmDue(id));
                }
            }
        }
        // Starting, stopping or ringing changes what the compact island shows.
        self.restart_compact_content();
        Task::none()
    }

    /// The timer ran out or an alarm came: ring, and show it.
    pub(super) fn ring(&mut self, ringing: Ringing) -> Task<AppMessage> {
        if ringing == Ringing::Timer {
            self.timers.countdown.finish();
        }
        self.timers.ringing = Some((ringing, Instant::now()));
        self.restart_compact_content();
        Task::none()
    }

    pub(super) fn timer_subscriptions(&self) -> Vec<Subscription<AppMessage>> {
        let mut subscriptions = Vec::new();
        if let Some(ends) = self.timers.countdown.ends() {
            subscriptions.push(Subscription::run_with(ends, until_instant).map(|()| AppMessage::TimerDone));
        }
        if let Some((id, at)) = self.timers.alarms.next(Local::now()) {
            subscriptions.push(Subscription::run_with((id, at), until_time).map(AppMessage::AlarmDue));
        }
        if self.timers.ringing.is_some() {
            subscriptions.push(Subscription::run(ring_sound));
        }
        subscriptions
    }

    /// Whether a running timer or stopwatch shows large below the compact island.
    pub(super) fn timer_popup_shown(&self) -> bool {
        self.config.timer_popup
            && self.shows(Tab::Timer)
            && (self.timers.countdown.running() || self.timers.stopwatch.running())
    }

    pub(super) fn load_alarms(&mut self) {
        use cosmic::cosmic_config::ConfigGet;
        if let Some(handle) = &self.state_handle {
            self.timers.alarms = handle.get(ALARMS_KEY).unwrap_or_default();
        }
    }

    pub(super) fn save_alarms(&self) {
        use cosmic::cosmic_config::ConfigSet;
        if let Some(handle) = &self.state_handle
            && let Err(err) = handle.set(ALARMS_KEY, self.timers.alarms.clone())
        {
            tracing::warn!("failed to save the alarms: {err}");
        }
    }

    /// The running timer and stopwatch as a few characters next to the clock.
    pub(super) fn timer_inline(&self, height: f32) -> Option<Element<'_, AppMessage>> {
        if self.config.timer_popup || !self.shows(Tab::Timer) {
            return None;
        }
        let now = Instant::now();
        let spacing = cosmic::theme::spacing();
        let item = |icon, time: String| {
            widget::Row::new()
                .push(widget::icon(icon).size((height * 0.45).round() as u16))
                .push(font::body(time).font(font::semibold()).class(cosmic::theme::Text::Custom(accent_text)))
                .spacing(spacing.space_xxxs)
                .align_y(Alignment::Center)
        };
        let mut row = widget::Row::new().spacing(spacing.space_xs).align_y(Alignment::Center);
        let mut any = false;
        if self.timers.countdown.running() {
            any = true;
            row = row.push(item(
                icons::timer(),
                timers::format(timers::ceil_seconds(self.timers.countdown.remaining(now)), false),
            ));
        }
        if self.timers.stopwatch.running() {
            any = true;
            row = row.push(item(icons::stopwatch(), timers::format(self.timers.stopwatch.elapsed(now), false)));
        }
        any.then(|| row.into())
    }

    /// What hangs below the compact island for the timers: what rings, or the
    /// running timer and stopwatch with their buttons.
    pub(super) fn timer_drop_down(&self) -> Option<Element<'_, AppMessage>> {
        let spacing = cosmic::theme::spacing();
        if let Some((ringing, _)) = self.timers.ringing {
            let (icon, title, detail) = match ringing {
                Ringing::Timer => (icons::timer(), fl!("timer-done"), timers::format(self.timers.countdown.total, false)),
                Ringing::Alarm(id) => (
                    icons::alarm(),
                    fl!("alarm"),
                    self.timers
                        .alarms
                        .list
                        .iter()
                        .find(|a| a.id == id)
                        .map(|a| a.time().format("%H:%M").to_string())
                        .unwrap_or_default(),
                ),
            };
            let second = match ringing {
                Ringing::Timer => form_button(fl!("timer-add-minute"), button_plate()).on_press(Message::AddMinute),
                Ringing::Alarm(_) => form_button(fl!("alarm-snooze"), button_plate()).on_press(Message::Snooze),
            };
            let row = widget::Row::new()
                .push(badge(icon))
                .push(
                    widget::Column::new()
                        .push(font::caption(title).font(font::semibold()).class(cosmic::theme::Text::Custom(secondary_text)))
                        .push(font::title4(detail).font(font::bold()))
                        .width(Length::Fill),
                )
                .push(Element::from(second).map(AppMessage::Timer))
                .push(
                    form_button(fl!("timer-stop"), cosmic::theme::Button::Suggested)
                        .on_press(AppMessage::Timer(Message::Dismiss)),
                )
                .spacing(spacing.space_s)
                .align_y(Alignment::Center)
                .width(Length::Fill);
            return Some(row.into());
        }
        if !self.timer_popup_shown() {
            return None;
        }
        let now = Instant::now();
        let mut column = widget::Column::new().spacing(spacing.space_xs).width(Length::Fill);
        if self.timers.countdown.running() {
            let countdown = &self.timers.countdown;
            column = column.push(running_row(
                icons::timer(),
                fl!("timer"),
                timers::format(timers::ceil_seconds(countdown.remaining(now)), false),
                Some(countdown.progress(now)),
                vec![
                    island_button(icons::named("media-playback-pause-symbolic"), false, AppMessage::Timer(Message::CountdownToggle)),
                    island_button(icons::named("process-stop-symbolic"), false, AppMessage::Timer(Message::CountdownReset)),
                ],
            ));
        }
        if self.timers.stopwatch.running() {
            column = column.push(running_row(
                icons::stopwatch(),
                fl!("stopwatch"),
                timers::format(self.timers.stopwatch.elapsed(now), false),
                None,
                vec![
                    island_button(icons::named("media-playback-pause-symbolic"), false, AppMessage::Timer(Message::StopwatchToggle)),
                    island_button(icons::named("view-refresh-symbolic"), false, AppMessage::Timer(Message::StopwatchLap)),
                ],
            ));
        }
        Some(column.into())
    }

    pub(super) fn timer_tab(&self) -> Element<'_, AppMessage> {
        let spacing = cosmic::theme::spacing();
        let page = self.timers.page;
        let mut pages = widget::Row::new().spacing(spacing.space_xxxs).align_y(Alignment::Center);
        for (p, label) in [
            (Page::Stopwatch, fl!("stopwatch")),
            (Page::Timer, fl!("timer")),
            (Page::Alarms, fl!("alarms")),
        ] {
            pages = pages.push(
                button::custom(font::body(label))
                    .padding([spacing.space_xxxs, spacing.space_xs])
                    .class(chip_class(page == p))
                    .on_press(Message::Page(p)),
            );
        }
        let body = match page {
            Page::Stopwatch => self.stopwatch_page(),
            Page::Timer => self.countdown_page(),
            Page::Alarms => self.alarms_page(),
        };
        let mut column = widget::Column::new()
            .push(Element::from(pages).map(AppMessage::Timer))
            .spacing(spacing.space_xs);
        if let Some(ringing) = self.timer_drop_down().filter(|_| self.timers.ringing.is_some()) {
            column = column.push(
                container(ringing)
                    .padding(spacing.space_xs)
                    .class(cosmic::theme::Container::custom(|theme| {
                        plate_style(theme, [theme.cosmic().radius_m()[0]; 4])
                    })),
            );
        }
        column
            .push(body.map(AppMessage::Timer))
            .padding([0, spacing.space_xs, spacing.space_xxs, spacing.space_xs])
            .into()
    }

    fn stopwatch_page(&self) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let stopwatch = &self.timers.stopwatch;
        let now = Instant::now();
        let running = stopwatch.running();
        let buttons = widget::Row::new()
            .push(
                form_button(
                    if running { fl!("pause") } else if stopwatch.active() { fl!("resume") } else { fl!("start") },
                    cosmic::theme::Button::Suggested,
                )
                .on_press(Message::StopwatchToggle),
            )
            .push(form_button(fl!("lap"), button_plate()).on_press_maybe(running.then_some(Message::StopwatchLap)))
            .push(
                form_button(fl!("reset"), button_plate())
                    .on_press_maybe(stopwatch.active().then_some(Message::StopwatchReset)),
            )
            .spacing(spacing.space_xs);

        let mut laps = widget::Column::new().spacing(spacing.space_xxs);
        let mut previous = Duration::ZERO;
        let mut rows = Vec::new();
        for (i, at) in stopwatch.laps.iter().enumerate() {
            let number = i + 1;
            rows.push(
                widget::Row::new()
                    .push(font::body(fl!("lap-number", number = number)).width(Length::Fill))
                    .push(
                        font::body(format!("+{}", timers::format(*at - previous, true)))
                            .class(cosmic::theme::Text::Custom(secondary_text)),
                    )
                    .push(font::body(timers::format(*at, true)).font(font::semibold()))
                    .spacing(spacing.space_m),
            );
            previous = *at;
        }
        for row in rows.into_iter().rev() {
            laps = laps.push(row);
        }

        widget::Column::new()
            .push(digits(timers::format(stopwatch.elapsed(now), true)))
            .push(buttons)
            .push(widget::scrollable(laps).height(Length::Fixed(64.0)))
            .spacing(spacing.space_xs)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .into()
    }

    fn countdown_page(&self) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let countdown = &self.timers.countdown;
        let now = Instant::now();
        let running = countdown.running();
        let buttons = widget::Row::new()
            .push(
                form_button(
                    if running { fl!("pause") } else if countdown.active() { fl!("resume") } else { fl!("start") },
                    cosmic::theme::Button::Suggested,
                )
                .on_press_maybe(
                    (running || !countdown.remaining(now).is_zero()).then_some(Message::CountdownToggle),
                ),
            )
            .push(
                form_button(fl!("reset"), button_plate())
                    .on_press_maybe(countdown.active().then_some(Message::CountdownReset)),
            )
            .push(form_button(fl!("timer-add-minute"), button_plate()).on_press(Message::AddMinute))
            .spacing(spacing.space_xs);

        let mut presets = widget::Row::new().spacing(spacing.space_xxxs).align_y(Alignment::Center);
        for minutes in PRESETS {
            presets = presets.push(
                button::custom(font::body(fl!("minutes-short", minutes = minutes)))
                    .padding([spacing.space_xxxs, spacing.space_xs])
                    .class(chip_class(countdown.total == Duration::from_secs(minutes * 60)))
                    .on_press(Message::CountdownPreset(minutes)),
            );
        }
        presets = presets
            .push(widget::Space::new().width(Length::Fixed(f32::from(spacing.space_xs))))
            .push(
                widget::text_input(fl!("timer-custom"), self.timers.countdown_input.clone())
                    .font(font::default())
                    .on_input(Message::CountdownInput)
                    .on_submit(|_| Message::CountdownSubmit)
                    .width(Length::Fixed(110.0)),
            );

        widget::Column::new()
            .push(digits(timers::format(timers::ceil_seconds(countdown.remaining(now)), false)))
            .push(container(progress(countdown.progress(now))).width(Length::Fixed(200.0)))
            .push(buttons)
            .push(presets)
            .spacing(spacing.space_xs)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .into()
    }

    fn alarms_page(&self) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let first = crate::modules::calendar::weekday_from_config(self.time_config.first_day_of_week);
        let names = crate::modules::calendar::weekday_names(first, self.language);
        let first = first.num_days_from_monday() as u8;
        let now = Local::now();

        let mut list = widget::Column::new().spacing(spacing.space_xs);
        if self.timers.alarms.list.is_empty() {
            list = list.push(
                font::body(fl!("alarms-empty")).class(cosmic::theme::Text::Custom(secondary_text)),
            );
        }
        for alarm in &self.timers.alarms.list {
            let id = alarm.id;
            let mut days = widget::Row::new().spacing(2).align_y(Alignment::Center);
            for (i, name) in names.iter().enumerate() {
                let day = (first + i as u8) % 7;
                days = days.push(
                    button::custom(font::caption(name.clone()))
                        .padding([2, spacing.space_xxs])
                        .class(chip_class(alarm.days.contains(&day)))
                        .on_press(Message::AlarmDay(id, day)),
                );
            }
            let next = match alarm.next(now) {
                Some(at) => fl!("alarm-in", time = until(at - now)),
                None => fl!("alarm-off"),
            };
            list = list.push(
                widget::Row::new()
                    .push(
                        widget::Column::new()
                            .push(font::title3(alarm.time().format("%H:%M").to_string()).font(font::bold()))
                            .push(font::caption(next).class(cosmic::theme::Text::Custom(secondary_text)))
                            .width(Length::Fixed(110.0)),
                    )
                    .push(container(days).width(Length::Fill))
                    .push(widget::toggler(alarm.enabled).on_toggle(move |v| Message::AlarmToggle(id, v)))
                    .push(island_button_sized(icons::trash(), false, Some(Message::AlarmRemove(id)), 16))
                    .spacing(spacing.space_s)
                    .align_y(Alignment::Center),
            );
        }

        let add = widget::Row::new()
            .push(
                widget::text_input(fl!("alarm-time"), self.timers.alarm_input.clone())
                    .font(font::default())
                    .on_input(Message::AlarmInput)
                    .on_submit(|_| Message::AlarmAdd)
                    .width(Length::Fixed(110.0)),
            )
            .push(
                form_button(fl!("alarm-add"), cosmic::theme::Button::Suggested)
                    .on_press_maybe(timers::parse_time(&self.timers.alarm_input).map(|_| Message::AlarmAdd)),
            )
            .spacing(spacing.space_xs)
            .align_y(Alignment::Center);

        widget::Column::new()
            .push(widget::scrollable(list).height(Length::Fixed(130.0)))
            .push(add)
            .push(font::caption(fl!("alarms-hint")).class(cosmic::theme::Text::Custom(secondary_text)))
            .spacing(spacing.space_s)
            .width(Length::Fill)
            .into()
    }
}

/// "2 h 5 min", "12 min", "<1 min".
fn until(left: chrono::TimeDelta) -> String {
    let minutes = left.num_minutes() + 1;
    match (minutes / 60, minutes % 60) {
        (0, m) => fl!("minutes-short", minutes = m),
        (h, 0) => fl!("hours-short", hours = h),
        (h, m) => format!("{} {}", fl!("hours-short", hours = h), fl!("minutes-short", minutes = m)),
    }
}

/// The big time on the tab.
fn digits(text: String) -> Element<'static, Message> {
    font::text(text).size(DIGITS).font(font::semibold()).into()
}

/// The icon of what runs, on a round accent plate.
fn badge(icon: cosmic::widget::icon::Handle) -> Element<'static, AppMessage> {
    container(widget::icon(icon).size(16))
        .width(Length::Fixed(32.0))
        .height(Length::Fixed(32.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .class(cosmic::theme::Container::custom(|theme| {
            let cosmic = theme.cosmic();
            container::Style {
                background: Some(faded(cosmic.accent_color()).into()),
                icon_color: Some(faded(cosmic.on_accent_color())),
                border: cosmic::iced::Border { radius: 999.0.into(), ..Default::default() },
                ..Default::default()
            }
        }))
        .into()
}

/// A running timer or stopwatch below the compact island.
fn running_row(
    icon: cosmic::widget::icon::Handle,
    label: String,
    time: String,
    progress_share: Option<f32>,
    buttons: Vec<Element<'static, AppMessage>>,
) -> Element<'static, AppMessage> {
    let spacing = cosmic::theme::spacing();
    let mut text = widget::Column::new()
        .push(font::caption(label).font(font::semibold()).class(cosmic::theme::Text::Custom(secondary_text)))
        .push(font::title4(time).font(font::bold()))
        .spacing(1)
        .width(Length::Fill);
    if let Some(share) = progress_share {
        text = text.push(progress(share));
    }
    let mut row = widget::Row::new()
        .push(badge(icon))
        .push(text)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center);
    for button in buttons {
        row = row.push(button);
    }
    row.into()
}

/// A thin bar filling with the time gone.
fn progress<M: 'static>(share: f32) -> Element<'static, M> {
    let filled = (share.clamp(0.0, 1.0) * 1000.0).round() as u16;
    let mut row = widget::Row::new().height(Length::Fill);
    if filled > 0 {
        row = row.push(
            container(widget::Space::new())
                .width(Length::FillPortion(filled))
                .height(Length::Fill)
                .class(cosmic::theme::Container::custom(|theme| container::Style {
                    background: Some(faded(theme.cosmic().accent_color()).into()),
                    border: cosmic::iced::Border { radius: 2.0.into(), ..Default::default() },
                    ..Default::default()
                })),
        );
    }
    if filled < 1000 {
        row = row.push(widget::Space::new().width(Length::FillPortion(1000 - filled)));
    }
    container(row)
        .width(Length::Fill)
        .height(Length::Fixed(3.0))
        .class(cosmic::theme::Container::custom(|theme| plate_style(theme, [2.0; 4])))
        .into()
}

/// A secondary button: a faint plate, like the tabs.
fn button_plate() -> cosmic::theme::Button {
    super::view::button_class(true)
}

/// Wakes up at `at`.
fn until_instant(at: &Instant) -> impl cosmic::iced::futures::Stream<Item = ()> + use<> {
    let at = *at;
    cosmic::iced::futures::stream::once(async move {
        tokio::time::sleep_until(at.into()).await;
    })
}

/// Wakes up at the wall-clock time of an alarm, also after the computer slept
/// (the monotonic clock stands still meanwhile, so it is looked at often).
fn until_time(alarm: &(u64, DateTime<Local>)) -> impl cosmic::iced::futures::Stream<Item = u64> + use<> {
    let (id, at) = *alarm;
    cosmic::iced::futures::stream::once(async move {
        loop {
            let left = at - Local::now();
            if left <= chrono::TimeDelta::zero() {
                break;
            }
            let wait = left.to_std().unwrap_or_default().min(Duration::from_secs(30));
            tokio::time::sleep(wait).await;
        }
        id
    })
}

/// Plays the alarm sound over and over, for two minutes at most. Ends (and
/// stops the sound) when the subscription goes.
fn ring_sound() -> impl cosmic::iced::futures::Stream<Item = AppMessage> {
    cosmic::iced::stream::channel(1, |_output: cosmic::iced::futures::channel::mpsc::Sender<AppMessage>| async move {
        const SOUND: &str = "/usr/share/sounds/freedesktop/stereo/alarm-clock-elapsed.oga";
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(120) {
            let mut played = false;
            for player in ["pw-play", "paplay"] {
                let child = tokio::process::Command::new(player).arg(SOUND).kill_on_drop(true).spawn();
                if let Ok(mut child) = child {
                    played = child.wait().await.is_ok_and(|s| s.success());
                    if played {
                        break;
                    }
                }
            }
            if !played {
                // No way to play it; the island still shows what rings.
                break;
            }
        }
        std::future::pending::<()>().await;
    })
}
