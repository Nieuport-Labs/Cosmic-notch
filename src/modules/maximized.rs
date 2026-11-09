// SPDX-License-Identifier: GPL-3.0-only

//! Outputs where a maximized window is in front. There, cosmic-panel drops
//! its gap and margin (unless told to keep its style), so the island has to
//! move up with it. The panel tells nobody; we watch the windows as it does.

use std::collections::BTreeSet;

use cosmic::cctk::cosmic_protocols::toplevel_info::v1::client::zcosmic_toplevel_handle_v1::State;
use cosmic::cctk::sctk::output::{OutputHandler, OutputState};
use cosmic::cctk::sctk::registry::{ProvidesRegistryState, RegistryState};
use cosmic::cctk::toplevel_info::{ToplevelInfoHandler, ToplevelInfoState};
use cosmic::cctk::wayland_client::globals::registry_queue_init;
use cosmic::cctk::wayland_client::protocol::wl_output;
use cosmic::cctk::wayland_client::{Connection, QueueHandle};
use cosmic::cctk::wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use cosmic::cctk::wayland_protocols::ext::workspace::v1::client::ext_workspace_handle_v1;
use cosmic::cctk::workspace::{WorkspaceHandler, WorkspaceState};
use cosmic::cctk::sctk;
use cosmic::iced::futures::{SinkExt, Stream, channel::mpsc};

/// Names of the outputs with a maximized window in front, whenever they change.
pub fn watch() -> impl Stream<Item = Vec<String>> {
    cosmic::iced::stream::channel(4, |mut output: mpsc::Sender<Vec<String>>| async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        // Wayland events come on a connection of our own, dispatched in a thread.
        std::thread::Builder::new()
            .name("maximized".into())
            .spawn(move || {
                if let Err(err) = run(tx) {
                    tracing::warn!("cannot watch for maximized windows: {err}");
                }
            })
            .ok();
        while let Some(outputs) = rx.recv().await {
            if output.send(outputs).await.is_err() {
                break;
            }
        }
        std::future::pending::<()>().await;
    })
}

fn run(tx: tokio::sync::mpsc::UnboundedSender<Vec<String>>) -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init(&connection)?;
    let qh = queue.handle();
    let registry_state = RegistryState::new(&globals);
    let mut state = State_ {
        output_state: OutputState::new(&globals, &qh),
        workspace_state: WorkspaceState::new(&registry_state, &qh),
        toplevel_info_state: ToplevelInfoState::new(&registry_state, &qh),
        registry_state,
        tx,
        sent: None,
    };
    loop {
        queue.blocking_dispatch(&mut state)?;
        if state.tx.is_closed() {
            return Ok(());
        }
    }
}

struct State_ {
    output_state: OutputState,
    registry_state: RegistryState,
    workspace_state: WorkspaceState,
    toplevel_info_state: ToplevelInfoState,
    tx: tokio::sync::mpsc::UnboundedSender<Vec<String>>,
    sent: Option<Vec<String>>,
}

impl State_ {
    /// Works out the outputs as cosmic-panel does, and sends them if they changed.
    fn update(&mut self) {
        let maximized: Vec<_> = self
            .toplevel_info_state
            .toplevels()
            .filter(|t| t.state.contains(&State::Maximized))
            .collect();
        let mut outputs: Vec<&wl_output::WlOutput> = Vec::new();
        for group in self.workspace_state.workspace_groups() {
            let front = group.workspaces.iter().any(|w| {
                self.workspace_state
                    .workspace_info(w)
                    .is_some_and(|info| info.state.contains(ext_workspace_handle_v1::State::Active))
                    && maximized.iter().any(|t| t.workspace.contains(w))
            });
            if front {
                outputs.extend(group.outputs.iter());
            }
        }
        // A maximized window on every workspace is in front wherever it is.
        for toplevel in maximized.iter().filter(|t| t.state.contains(&State::Sticky)) {
            outputs.extend(toplevel.output.iter());
        }
        let names: BTreeSet<String> = outputs
            .into_iter()
            .filter_map(|o| self.output_state.info(o).and_then(|i| i.name))
            .collect();
        let names: Vec<String> = names.into_iter().collect();
        if self.sent.as_ref() != Some(&names) {
            self.sent = Some(names.clone());
            let _ = self.tx.send(names);
        }
    }
}

impl ProvidesRegistryState for State_ {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    sctk::registry_handlers!(OutputState);
}

impl OutputHandler for State_ {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.update();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.update();
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.update();
    }
}

impl WorkspaceHandler for State_ {
    fn workspace_state(&mut self) -> &mut WorkspaceState {
        &mut self.workspace_state
    }

    fn done(&mut self) {
        self.update();
    }
}

impl ToplevelInfoHandler for State_ {
    fn toplevel_info_state(&mut self) -> &mut ToplevelInfoState {
        &mut self.toplevel_info_state
    }

    fn new_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ExtForeignToplevelHandleV1) {}

    fn update_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ExtForeignToplevelHandleV1) {}

    fn toplevel_closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ExtForeignToplevelHandleV1) {}

    fn info_done(&mut self, _: &Connection, _: &QueueHandle<Self>) {
        self.update();
    }
}

sctk::delegate_output!(State_);
sctk::delegate_registry!(State_);
cosmic::cctk::delegate_workspace!(State_);
cosmic::cctk::delegate_toplevel_info!(State_);

