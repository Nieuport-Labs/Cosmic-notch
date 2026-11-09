// SPDX-License-Identifier: GPL-3.0-only

//! The phone: its tab, its card on the home page, and its notifications
//! dropping down from the compact island.

use std::time::Duration;

use cosmic::app::Task;
use cosmic::iced::advanced::text::{Ellipsize, EllipsizeHeightLimit};
use cosmic::iced::{Alignment, Color, Length};
use cosmic::widget::{self, container};
use cosmic::Element;

use super::view::{accent_text, button_class, island_button, plate_style, secondary_text};
use super::{Island, Message, PHONE_BATTERY_KEY, Tab, delayed};
use crate::fl;
use crate::icons;
use crate::island::fade::faded;
use crate::island::font;
use crate::modules::phone::{Action, Battery, Event, Notification, Phone};

/// How long a notification stays in the compact island.
const BANNER_TIME: Duration = Duration::from_secs(6);
/// How many notifications the phone tab keeps, and how many it shows.
const LOG_LENGTH: usize = 20;
const SHOWN_NOTIFICATIONS: usize = 3;
/// Width of the phone on the home page; the page grows by this and a gap.
pub const HOME_PHONE_WIDTH: f32 = 150.0;
/// Width of the phone on its tab.
const TAB_PHONE_WIDTH: f32 = 120.0;

impl Island {
    pub(super) fn phone_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Phone(phone) => {
                let phone = phone.map(|mut phone| {
                    // The phone only tells its battery when it changes; until then, the last one.
                    match phone.battery {
                        Some(battery) => self.save_battery(&phone.id, battery),
                        None => phone.battery = self.saved_battery(&phone.id),
                    }
                    phone
                });
                self.phone = phone;
                if self.phone.is_none() && self.tab == Tab::Phone {
                    self.tab = self.first_tab();
                }
            }
            Event::Notification(notification) => {
                self.phone_log.push_front(notification.clone());
                self.phone_log.truncate(LOG_LENGTH);
                // Only dropped down while the island is closed; open, the phone tab lists it.
                if !self.config.phone_notifications || self.surfaces.values().any(|s| s.expanded) {
                    return Task::none();
                }
                self.banner_generation += 1;
                self.banner = Some((notification, self.banner_generation));
                self.restart_compact_content();
                return delayed(BANNER_TIME, Message::BannerElapsed(self.banner_generation));
            }
        }
        Task::none()
    }

    fn saved_battery(&self, id: &str) -> Option<Battery> {
        use cosmic::cosmic_config::ConfigGet;
        let (saved_id, level, charging): (String, i32, bool) =
            self.state_handle.as_ref()?.get(PHONE_BATTERY_KEY).ok()?;
        (saved_id == id).then_some(Battery { level, charging })
    }

    fn save_battery(&self, id: &str, battery: Battery) {
        use cosmic::cosmic_config::ConfigSet;
        if self.saved_battery(id) == Some(battery) {
            return;
        }
        if let Some(handle) = &self.state_handle
            && let Err(err) = handle.set(PHONE_BATTERY_KEY, (id.to_owned(), battery.level, battery.charging))
        {
            tracing::warn!("failed to save the phone's battery: {err}");
        }
    }

    /// Whether the home page shows the phone next to everything else.
    pub(super) fn home_shows_phone(&self) -> bool {
        self.phone.is_some() && self.config.shows_card(crate::config::HomeCard::Phone)
    }

    /// The phone on the home page: a drawing of it, its model and battery.
    pub(super) fn home_phone(&self) -> Option<Element<'_, Message>> {
        let phone = self.phone.as_ref()?;
        let spacing = cosmic::theme::spacing();
        let card = widget::Column::new()
            .push(mockup(phone, 76.0))
            .push(
                font::heading(phone.name.clone())
                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
            )
            .push(
                font::caption(fl!("phone-connected"))
                    .font(font::semibold())
                    .class(cosmic::theme::Text::Custom(accent_text)),
            )
            .spacing(spacing.space_xxs)
            .align_x(Alignment::Center)
            .width(Length::Fixed(HOME_PHONE_WIDTH));
        Some(
            widget::mouse_area(container(card).padding([spacing.space_xxs, 0]))
                .on_press(Message::SelectTab(Tab::Phone))
                .into(),
        )
    }

    pub(super) fn phone_tab(&self) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let Some(phone) = &self.phone else {
            return self.placeholder(fl!("phone-none"));
        };

        // What can be done with the phone, in a menu opposite its name.
        let action = |icon: &'static str, label: String, action: Action| {
            widget::button::custom(
                widget::Row::new()
                    .push(widget::icon(icons::named(icon)).size(16))
                    .push(font::body(label))
                    .spacing(spacing.space_xs)
                    .align_y(Alignment::Center),
            )
            .padding([spacing.space_xxs, spacing.space_s])
            .width(Length::Fill)
            .class(button_class(false))
            .on_press(Message::PhoneAction(action))
        };
        let title = widget::Row::new()
            .push(
                font::title3(phone.name.clone())
                    .font(font::bold())
                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
                    .width(Length::Fill),
            )
            .push(widget::tooltip(
                island_button(icons::named("view-more-symbolic"), self.phone_menu, Message::TogglePhoneMenu),
                font::caption(fl!("phone-actions")),
                widget::tooltip::Position::Bottom,
            ))
            .align_y(Alignment::Center);

        let mut log = widget::Column::new().spacing(spacing.space_s);
        if self.phone_log.is_empty() {
            log = log.push(
                font::body(fl!("phone-no-notifications")).class(cosmic::theme::Text::Custom(secondary_text)),
            );
        }
        for notification in self.phone_log.iter().take(SHOWN_NOTIFICATIONS) {
            log = log.push(notification_row(notification, self.now, false));
        }

        let details = widget::Column::new()
            .push(title)
            .push(status_line(phone))
            .push(widget::Space::new().height(Length::Fixed(f32::from(spacing.space_xxs))))
            .push(
                font::heading(fl!("phone-notifications"))
                    .class(cosmic::theme::Text::Custom(accent_text)),
            )
            .push(log)
            .spacing(spacing.space_xs)
            .width(Length::Fill)
            // As tall as the phone beside it, so the menu has room to hang.
            .height(Length::Fixed((TAB_PHONE_WIDTH * 2.05).round()));

        // The menu hangs from its button over the notifications, inside the island.
        let details: Element<'_, Message> = if self.phone_menu {
            let menu = container(
                widget::Column::new()
                    .push(action("find-location-symbolic", fl!("phone-ring"), Action::Ring))
                    .push(action("edit-paste-symbolic", fl!("phone-clipboard"), Action::SendClipboard))
                    .push(action("folder-symbolic", fl!("phone-browse"), Action::Browse))
                    .push(action("network-transmit-receive-symbolic", fl!("phone-ping"), Action::Ping))
                    .spacing(2),
            )
            .padding(spacing.space_xxs)
            .width(Length::Fixed(220.0))
            .class(cosmic::theme::Container::custom(|theme| {
                let cosmic = theme.cosmic();
                let bg = cosmic.background(theme.transparent);
                container::Style {
                    background: Some(faded(cosmic.primary(false).base).into()),
                    border: cosmic::iced::Border {
                        radius: cosmic.radius_m().into(),
                        width: 1.0,
                        color: faded(bg.divider),
                    },
                    ..Default::default()
                }
            }));
            let menu = container(menu)
                .width(Length::Fill)
                .align_x(Alignment::End)
                .padding([40, 0, 0, 0]);
            cosmic::iced::widget::stack![details, menu].into()
        } else {
            details.into()
        };

        widget::Row::new()
            .push(mockup(phone, TAB_PHONE_WIDTH))
            .push(details)
            .spacing(spacing.space_l)
            .padding([spacing.space_xxs, spacing.space_xs])
            .into()
    }

    /// The notification dropping down from the compact island.
    pub(super) fn banner_view(&self) -> Option<Element<'_, Message>> {
        let (notification, _) = self.banner.as_ref()?;
        Some(
            container(notification_row(notification, self.now, true))
                .width(Length::Fill)
                .into(),
        )
    }
}

/// "Connected · 82 % · charging".
fn status_line(phone: &Phone) -> Element<'static, Message> {
    let mut parts = vec![fl!("phone-connected")];
    if let Some(battery) = phone.battery {
        parts.push(format!("{} %", battery.level));
        if battery.charging {
            parts.push(fl!("phone-charging"));
        }
    }
    font::caption(parts.join(" · "))
        .font(font::semibold())
        .class(cosmic::theme::Text::Custom(secondary_text))
        .into()
}

/// One notification: the app's initial on a round plate, the app and when,
/// its title and text.
fn notification_row(
    notification: &Notification,
    now: chrono::DateTime<chrono::Local>,
    banner: bool,
) -> Element<'static, Message> {
    let spacing = cosmic::theme::spacing();
    let app = if notification.app.is_empty() { fl!("phone") } else { notification.app.clone() };
    let initial = app.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    let size = if banner { 38.0 } else { 32.0 };
    let avatar = container(font::heading(initial).font(font::bold()))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .class(cosmic::theme::Container::custom(|theme| {
            let cosmic = theme.cosmic();
            container::Style {
                background: Some(faded(cosmic.accent_color()).into()),
                text_color: Some(faded(cosmic.on_accent_color())),
                border: cosmic::iced::Border { radius: 999.0.into(), ..Default::default() },
                ..Default::default()
            }
        }));
    let minutes = (now - notification.at).num_minutes();
    let when = if minutes < 1 {
        fl!("phone-now")
    } else if minutes < 60 {
        fl!("phone-minutes-ago", minutes = minutes)
    } else {
        notification.at.format("%H:%M").to_string()
    };
    let lines = if banner { 2 } else { 1 };
    let mut text = widget::Column::new()
        .push(
            widget::Row::new()
                .push(
                    font::caption(app)
                        .font(font::semibold())
                        .class(cosmic::theme::Text::Custom(secondary_text))
                        .width(Length::Fill),
                )
                .push(font::caption(when).class(cosmic::theme::Text::Custom(secondary_text))),
        )
        .spacing(1)
        .width(Length::Fill);
    if !notification.title.is_empty() {
        text = text.push(
            font::body(notification.title.clone())
                .font(font::semibold())
                .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
        );
    }
    if !notification.text.is_empty() {
        text = text.push(
            font::body(notification.text.clone()).ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(lines))),
        );
    }
    widget::Row::new()
        .push(avatar)
        .push(text)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .into()
}

/// A drawing of a phone `width` wide: its screen fills with the battery,
/// and shows how much there is.
fn mockup(phone: &Phone, width: f32) -> Element<'static, Message> {
    let height = (width * 2.05).round();
    let bezel = (width * 0.06).round().max(3.0);
    let screen_height = height - 2.0 * bezel;
    let level = phone.battery.map(|b| b.level.clamp(0, 100));
    let charging = phone.battery.is_some_and(|b| b.charging);
    let radius = width * 0.2;
    let inner_radius = radius - bezel;

    // The battery as the screen's level, rising from the bottom.
    let filled = level.map_or(0.0, |l| l as f32 / 100.0) * screen_height;
    let low = level.is_some_and(|l| l <= 15) && !charging;
    let fill = container(widget::Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(filled.round()))
        .class(cosmic::theme::Container::custom(move |theme| {
            let cosmic = theme.cosmic();
            let color = if low { cosmic.destructive_color() } else { cosmic.accent_color() };
            container::Style {
                background: Some(faded(Color { a: 0.45, ..color.into() }).into()),
                border: cosmic::iced::Border {
                    radius: [0.0, 0.0, inner_radius, inner_radius].into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }));
    let fill = container(fill)
        .width(Length::Fill)
        .height(Length::Fixed(screen_height))
        .align_y(Alignment::End);

    let camera = container(widget::Space::new())
        .width(Length::Fixed((width * 0.28).round()))
        .height(Length::Fixed((width * 0.07).round().max(4.0)))
        .class(cosmic::theme::Container::custom(|theme| {
            let on = theme.cosmic().background(theme.transparent).on;
            container::Style {
                background: Some(faded(Color { a: 0.55, ..on.into() }).into()),
                border: cosmic::iced::Border { radius: 999.0.into(), ..Default::default() },
                ..Default::default()
            }
        }));
    let mut reading = widget::Row::new().spacing(2).align_y(Alignment::Center);
    if charging {
        reading = reading.push(widget::icon(icons::bolt()).size(if width >= 100.0 { 20 } else { 14 }));
    }
    let percent = level.map_or_else(|| "–".to_owned(), |l| format!("{l} %"));
    reading = reading.push(if width >= 100.0 {
        font::title2(percent).font(font::bold())
    } else {
        font::heading(percent).font(font::bold())
    });
    let screen_content = widget::Column::new()
        .push(camera)
        .push(widget::Space::new().height(Length::Fill))
        .push(reading)
        .push(widget::Space::new().height(Length::Fill))
        .align_x(Alignment::Center)
        .padding([bezel.max(4.0), 0.0])
        .height(Length::Fixed(screen_height))
        .width(Length::Fill);
    let screen = container(cosmic::iced::widget::stack![fill, screen_content])
        .width(Length::Fill)
        .height(Length::Fixed(screen_height))
        .clip(true)
        .class(cosmic::theme::Container::custom(move |theme| {
            plate_style(theme, [inner_radius; 4])
        }));

    container(screen)
        .padding(bezel)
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .class(cosmic::theme::Container::custom(move |theme| {
            let on = theme.cosmic().background(theme.transparent).on;
            container::Style {
                border: cosmic::iced::Border {
                    radius: radius.into(),
                    width: 2.0,
                    color: faded(Color { a: 0.5, ..on.into() }),
                },
                ..Default::default()
            }
        }))
        .into()
}
