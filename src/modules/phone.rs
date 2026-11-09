// SPDX-License-Identifier: GPL-3.0-only

//! The connected phone, through whichever KDE Connect service runs: KDE's own
//! daemon (`org.kde.kdeconnect`) or COSMIC Connect (`io.github.hepp3n.kdeconnect`).
//! Both talk the same protocol to the phone, but not the same D-Bus to us.

use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Local};
use cosmic::iced::futures::{SinkExt, Stream, StreamExt, channel::mpsc};
use zbus::message::Type as MessageType;
use zbus::zvariant::OwnedValue;
use zbus::{MatchRule, MessageStream};

const KDE: &str = "org.kde.kdeconnect";
const COSMIC: &str = "io.github.hepp3n.kdeconnect";
const COSMIC_PATH: &str = "/io/github/hepp3n/kdeconnect/Daemon";
const COSMIC_INTERFACE: &str = "io.github.hepp3n.kdeconnect.Daemon";

/// Which service the phone is reached through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Kde,
    Cosmic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    /// 0–100.
    pub level: i32,
    pub charging: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Phone {
    pub id: String,
    /// The model, as the phone names itself: "Pixel 8".
    pub name: String,
    pub battery: Option<Battery>,
    pub backend: Backend,
}

/// A notification that came from the phone.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    /// The app on the phone: "WhatsApp".
    pub app: String,
    pub title: String,
    pub text: String,
    pub at: DateTime<Local>,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The connected phone, or none.
    Phone(Option<Phone>),
    Notification(Notification),
}

/// What the island can ask of the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Make it ring, to find it.
    Ring,
    Ping,
    /// Send what is on the computer's clipboard.
    SendClipboard,
    /// Browse its files.
    Browse,
}

/// Watches for a phone and its notifications.
pub fn watch() -> impl Stream<Item = Event> {
    cosmic::iced::stream::channel(32, |mut output: mpsc::Sender<Event>| async move {
        loop {
            let result = match running().await {
                Some(Backend::Cosmic) => run_cosmic(&mut output).await,
                Some(Backend::Kde) => run_kde(&mut output).await,
                None => Ok(()),
            };
            if let Err(err) = result {
                tracing::warn!("KDE Connect watcher stopped: {err}");
            }
            let _ = output.send(Event::Phone(None)).await;
            // Neither service runs (or one just quit): look again now and then.
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    })
}

/// Asks the phone for something; errors only go to the log.
pub async fn act(phone: Phone, action: Action) {
    let result = async {
        let connection = super::media::connection().await?;
        let id = phone.id.as_str();
        match (phone.backend, action) {
            (Backend::Cosmic, Action::Ring) => cosmic_call(connection, "RingDevice", &(id,)).await,
            (Backend::Cosmic, Action::Ping) => cosmic_call(connection, "SendPing", &(id, "")).await,
            (Backend::Cosmic, Action::SendClipboard) => {
                cosmic_call(connection, "ShareClipboard", &(id,)).await
            }
            (Backend::Cosmic, Action::Browse) => cosmic_call(connection, "BrowseDevice", &(id,)).await,
            (Backend::Kde, action) => {
                let (plugin, method) = match action {
                    Action::Ring => ("findmyphone", "ring"),
                    Action::Ping => ("ping", "sendPing"),
                    Action::SendClipboard => ("clipboard", "sendClipboard"),
                    Action::Browse => ("sftp", "startBrowsing"),
                };
                connection
                    .call_method(
                        Some(KDE),
                        format!("/modules/kdeconnect/devices/{id}/{plugin}").as_str(),
                        Some(format!("org.kde.kdeconnect.device.{plugin}").as_str()),
                        method,
                        &(),
                    )
                    .await
                    .map(drop)
            }
        }
    }
    .await;
    if let Err(err) = result {
        tracing::warn!("{action:?} on {} failed: {err}", phone.name);
    }
}

async fn cosmic_call<B>(connection: &zbus::Connection, method: &str, body: &B) -> zbus::Result<()>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    connection
        .call_method(Some(COSMIC), COSMIC_PATH, Some(COSMIC_INTERFACE), method, body)
        .await
        .map(drop)
}

/// The service that runs, if any; KDE's daemon first. Asking either one
/// something would start it, so only names with an owner count.
pub async fn running() -> Option<Backend> {
    let connection = super::media::connection().await.ok()?;
    let dbus = zbus::fdo::DBusProxy::new(connection).await.ok()?;
    for (name, backend) in [(KDE, Backend::Kde), (COSMIC, Backend::Cosmic)] {
        let name = zbus::names::BusName::try_from(name).ok()?;
        if dbus.name_has_owner(name).await.unwrap_or(false) {
            return Some(backend);
        }
    }
    None
}

/// Whether a device of this KDE Connect type is a phone (or a tablet).
fn is_phone(kind: &str) -> bool {
    matches!(kind, "phone" | "smartphone" | "tablet")
}

/// Ends when the service quits.
async fn name_lost(name: &'static str) -> zbus::Result<MessageStream> {
    let connection = super::media::connection().await?;
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, name)?
        .build();
    MessageStream::for_match_rule(rule, connection, None).await
}

// --- COSMIC Connect ---

async fn run_cosmic(output: &mut mpsc::Sender<Event>) -> zbus::Result<()> {
    let connection = super::media::connection().await?;
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(COSMIC)?
        .interface(COSMIC_INTERFACE)?
        .build();
    let mut signals = MessageStream::for_match_rule(rule, connection, None).await?;
    let mut lost = name_lost(COSMIC).await?;

    // Its notifications from the phone go to the desktop's notification server.
    let (notify_tx, mut notifications) = tokio::sync::mpsc::unbounded_channel();
    let dbus = zbus::fdo::DBusProxy::new(connection).await?;
    let pid = dbus
        .get_connection_unix_process_id(zbus::names::BusName::try_from(COSMIC)?)
        .await
        .ok();
    let monitor = tokio::spawn(async move {
        if let Err(err) = watch_notifications(pid, notify_tx).await {
            tracing::warn!("cannot watch phone notifications: {err}");
        }
    });
    let _monitor = AbortOnDrop(monitor);

    // Battery only arrives when the phone sends it; keep the last per device.
    let mut batteries: HashMap<String, Battery> = HashMap::new();
    let mut devices = cosmic_devices(connection).await?;
    let mut sent = None;
    loop {
        let phone = devices.first().map(|(id, name)| Phone {
            id: id.clone(),
            name: name.clone(),
            battery: batteries.get(id).copied(),
            backend: Backend::Cosmic,
        });
        if sent.as_ref() != Some(&phone) {
            sent = Some(phone.clone());
            if output.send(Event::Phone(phone)).await.is_err() {
                return Ok(());
            }
        }
        tokio::select! {
            message = signals.next() => {
                let Some(Ok(message)) = message else { return Ok(()) };
                let member = message.header().member().map(|m| m.to_string()).unwrap_or_default();
                match member.as_str() {
                    "BatteryReceived" => {
                        if let Ok((id, level, charging)) = message.body().deserialize::<(String, i32, bool)>() {
                            batteries.insert(id, Battery { level, charging });
                        }
                    }
                    "DeviceConnected" | "DeviceDisconnected" | "DevicePaired" => {
                        devices = cosmic_devices(connection).await?;
                    }
                    _ => {}
                }
            }
            notification = notifications.recv() => {
                if let Some(notification) = notification
                    && output.send(Event::Notification(notification)).await.is_err()
                {
                    return Ok(());
                }
            }
            _ = lost.next() => return Ok(()),
        }
    }
}

/// Paired phones in reach, by id and name.
async fn cosmic_devices(connection: &zbus::Connection) -> zbus::Result<Vec<(String, String)>> {
    let reply = connection
        .call_method(Some(COSMIC), COSMIC_PATH, Some(COSMIC_INTERFACE), "ListDevices", &())
        .await?;
    let devices: Vec<(String, String, String, bool, bool)> = reply.body().deserialize()?;
    Ok(devices
        .into_iter()
        .filter(|(_, _, kind, paired, reachable)| *paired && *reachable && is_phone(kind))
        .map(|(id, name, ..)| (id, name))
        .collect())
}

/// Notifications that COSMIC Connect (process `pid`) shows on the desktop.
async fn watch_notifications(
    pid: Option<u32>,
    output: tokio::sync::mpsc::UnboundedSender<Notification>,
) -> zbus::Result<()> {
    // A monitor connection can only listen, so it is a connection of its own.
    let monitor = zbus::connection::Builder::session()?.build().await?;
    let rule = MatchRule::builder()
        .msg_type(MessageType::MethodCall)
        .interface("org.freedesktop.Notifications")?
        .member("Notify")?
        .build();
    zbus::fdo::MonitoringProxy::builder(&monitor)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?
        .become_monitor(&[rule], 0)
        .await?;
    let mut stream = MessageStream::from(&monitor);
    let dbus = zbus::fdo::DBusProxy::new(super::media::connection().await?).await?;
    while let Some(message) = stream.next().await {
        let Ok(message) = message else { continue };
        type Notify = (String, u32, String, String, String, Vec<String>, HashMap<String, OwnedValue>, i32);
        let Ok((app, _, _, title, text, _, hints, _)) = message.body().deserialize::<Notify>() else {
            continue;
        };
        let sender = message.header().sender().map(|s| s.to_owned());
        // Each notification comes on a short-lived connection of the service;
        // when it has gone before we ask, its hint has to tell.
        let from_service = match sender {
            Some(sender) => match dbus.get_connection_unix_process_id(sender.into()).await {
                Ok(sender_pid) => Some(sender_pid) == pid,
                Err(_) => hints.get("resident").is_some_and(|v| bool::try_from(v).unwrap_or(false)),
            },
            None => false,
        };
        if from_service && output.send(Notification { app, title, text, at: Local::now() }).is_err() {
            break;
        }
    }
    Ok(())
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// --- KDE Connect ---

async fn run_kde(output: &mut mpsc::Sender<Event>) -> zbus::Result<()> {
    let connection = super::media::connection().await?;
    let rule = MatchRule::builder().msg_type(MessageType::Signal).sender(KDE)?.build();
    let mut signals = MessageStream::for_match_rule(rule, connection, None).await?;
    let mut lost = name_lost(KDE).await?;
    let mut sent = None;
    let mut stale = true;
    loop {
        if stale {
            stale = false;
            let phone = kde_phone(connection).await;
            if sent.as_ref() != Some(&phone) {
                sent = Some(phone.clone());
                if output.send(Event::Phone(phone)).await.is_err() {
                    return Ok(());
                }
            }
        }
        tokio::select! {
            message = signals.next() => {
                let Some(Ok(message)) = message else { return Ok(()) };
                let header = message.header();
                if header.member().is_some_and(|m| m.as_str() == "notificationPosted") {
                    let path = header.path().map(|p| p.to_string()).unwrap_or_default();
                    if let Ok(public_id) = message.body().deserialize::<String>()
                        && let Some(notification) = kde_notification(connection, &path, &public_id).await
                        && output.send(Event::Notification(notification)).await.is_err()
                    {
                        return Ok(());
                    }
                } else {
                    // Devices, reachability and battery all signal; read them again
                    // once the burst is over.
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    stale = true;
                }
            }
            _ = lost.next() => return Ok(()),
        }
    }
}

async fn kde_property(connection: &zbus::Connection, path: &str, interface: &str, name: &str) -> Option<OwnedValue> {
    let reply = connection
        .call_method(
            Some(KDE),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(interface, name),
        )
        .await
        .ok()?;
    reply.body().deserialize().ok()
}

async fn kde_phone(connection: &zbus::Connection) -> Option<Phone> {
    let reply = connection
        .call_method(
            Some(KDE),
            "/modules/kdeconnect",
            Some("org.kde.kdeconnect.daemon"),
            "devices",
            &(true, true),
        )
        .await
        .ok()?;
    let ids: Vec<String> = reply.body().deserialize().ok()?;
    for id in ids {
        let path = format!("/modules/kdeconnect/devices/{id}");
        let device = "org.kde.kdeconnect.device";
        let kind = kde_property(connection, &path, device, "type").await.and_then(|v| String::try_from(v).ok());
        if !kind.as_deref().is_some_and(is_phone) {
            continue;
        }
        let name = kde_property(connection, &path, device, "name")
            .await
            .and_then(|v| String::try_from(v).ok())
            .unwrap_or_default();
        let battery_path = format!("{path}/battery");
        let battery_interface = "org.kde.kdeconnect.device.battery";
        let level = kde_property(connection, &battery_path, battery_interface, "charge")
            .await
            .and_then(|v| i32::try_from(v).ok());
        let charging = kde_property(connection, &battery_path, battery_interface, "isCharging")
            .await
            .and_then(|v| bool::try_from(v).ok());
        return Some(Phone {
            id,
            name,
            // KDE Connect says −1 until it knows.
            battery: level.filter(|l| *l >= 0).map(|level| Battery {
                level,
                charging: charging.unwrap_or(false),
            }),
            backend: Backend::Kde,
        });
    }
    None
}

async fn kde_notification(connection: &zbus::Connection, path: &str, public_id: &str) -> Option<Notification> {
    let path = format!("{path}/{public_id}");
    let interface = "org.kde.kdeconnect.device.notifications.notification";
    let text = |name: &'static str| {
        let path = path.clone();
        async move {
            kde_property(connection, &path, interface, name)
                .await
                .and_then(|v| String::try_from(v).ok())
                .unwrap_or_default()
        }
    };
    let (app, title, text) = (text("appName").await, text("title").await, text("text").await);
    (!title.is_empty() || !text.is_empty()).then(|| Notification { app, title, text, at: Local::now() })
}

/// Files to the phone, for the shelf's share page.
pub async fn send_files(phone_id: &str, backend: Backend, paths: Vec<std::path::PathBuf>) -> Result<(), String> {
    let connection = super::media::connection().await.map_err(|e| e.to_string())?;
    match backend {
        Backend::Cosmic => {
            let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
            cosmic_call(connection, "SendFiles", &(phone_id, paths)).await
        }
        Backend::Kde => {
            let urls: Vec<String> = paths.iter().map(|p| format!("file://{}", p.display())).collect();
            connection
                .call_method(
                    Some(KDE),
                    format!("/modules/kdeconnect/devices/{phone_id}/share").as_str(),
                    Some("org.kde.kdeconnect.device.share"),
                    "shareUrls",
                    &(urls,),
                )
                .await
                .map(drop)
        }
    }
    .map_err(|e| e.to_string())
}

/// Every paired device in reach of COSMIC Connect, by id, name and type.
pub async fn cosmic_share_targets() -> Vec<(String, String, String)> {
    let Ok(connection) = super::media::connection().await else {
        return Vec::new();
    };
    let Ok(reply) = connection
        .call_method(Some(COSMIC), COSMIC_PATH, Some(COSMIC_INTERFACE), "ListDevices", &())
        .await
    else {
        return Vec::new();
    };
    let devices: Vec<(String, String, String, bool, bool)> = reply.body().deserialize().unwrap_or_default();
    devices
        .into_iter()
        .filter(|(_, _, _, paired, reachable)| *paired && *reachable)
        .map(|(id, name, kind, ..)| (id, name, kind))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_and_tablets_count() {
        assert!(is_phone("phone"));
        assert!(is_phone("smartphone"));
        assert!(is_phone("tablet"));
        assert!(!is_phone("desktop"));
        assert!(!is_phone("laptop"));
    }
}
