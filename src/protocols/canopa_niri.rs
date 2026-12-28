//! canopa-niri-v1: niri's ids, workspace membership, scrolling layout and overview, attached to
//! wlr-foreign-toplevel-management and ext-workspace handles for the Canopa Shell.
//!
//! Extension objects hold the handle they extend. Each refresh sends what changed for the
//! handles the standard protocols still track; an object whose handle was closed or removed
//! sends nothing more.

use std::collections::HashMap;

use canopa_niri_protocol::server::canopa_niri_toplevel_v1::{self, CanopaNiriToplevelV1};
use canopa_niri_protocol::server::canopa_niri_v1::{self, CanopaNiriV1};
use canopa_niri_protocol::server::canopa_niri_workspace_v1::{self, CanopaNiriWorkspaceV1};
use canopa_niri_protocol::split_id;
use niri_ipc::{ColumnDisplay, PinSide, WindowLayout};
use smithay::reexports::wayland_protocols::ext::workspace::v1::server::ext_workspace_handle_v1::ExtWorkspaceHandleV1;
use smithay::reexports::wayland_protocols_wlr::foreign_toplevel::v1::server::zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1;
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::layout::workspace::WorkspaceId;
use crate::niri::State;
use crate::protocols::EmptyData;

const VERSION: u32 = 1;

pub struct CanopaNiriState {
    managers: Vec<CanopaNiriV1>,
    overview_open: bool,
    toplevels: HashMap<CanopaNiriToplevelV1, Extension<ZwlrForeignToplevelHandleV1, WindowInfo>>,
    workspaces: HashMap<CanopaNiriWorkspaceV1, Extension<ExtWorkspaceHandleV1, WorkspaceInfo>>,
}

/// The handle an extension object extends, and what the object last sent.
struct Extension<H, T> {
    handle: H,
    sent: Option<T>,
}

#[derive(Clone, PartialEq)]
struct WindowInfo {
    id: u64,
    workspace: u64,
    floating: bool,
    urgent: bool,
    layout: WindowLayout,
}

#[derive(Clone, Copy, PartialEq)]
struct WorkspaceInfo {
    id: u64,
    focused: bool,
    active_window: u64,
}

pub struct CanopaNiriGlobalData {
    filter: Box<dyn for<'c> Fn(&'c Client) -> bool + Send + Sync>,
}

pub trait CanopaNiriHandler {
    fn canopa_niri_state(&mut self) -> &mut CanopaNiriState;
}

impl CanopaNiriState {
    pub fn new<D, F>(display: &DisplayHandle, filter: F) -> Self
    where
        D: GlobalDispatch<CanopaNiriV1, CanopaNiriGlobalData>,
        D: 'static,
        F: for<'c> Fn(&'c Client) -> bool + Send + Sync + 'static,
    {
        let global_data = CanopaNiriGlobalData {
            filter: Box::new(filter),
        };
        display.create_global::<D, CanopaNiriV1, _>(VERSION, global_data);
        Self {
            managers: Vec::new(),
            overview_open: false,
            toplevels: HashMap::new(),
            workspaces: HashMap::new(),
        }
    }

    /// Tells the shell that a workspace label was clicked in the overview.
    pub fn workspace_label_clicked(&self, id: u64) {
        let (hi, lo) = split_id(id);
        for manager in &self.managers {
            manager.workspace_label_clicked(hi, lo);
        }
    }
}

/// Sends what changed since the last refresh. Runs after the foreign toplevel and ext-workspace
/// refreshes, so the handles they track are current.
// Wayland objects hash by their protocol id, which their interior mutability does not touch.
#[allow(clippy::mutable_key_type)]
pub fn refresh(state: &mut State) {
    let _span = tracy_client::span!("canopa_niri::refresh");

    let niri = &mut state.niri;
    let protocol_state = &mut niri.canopa_niri_state;

    let open = niri.layout.is_overview_open();
    if protocol_state.overview_open != open {
        protocol_state.overview_open = open;
        for manager in &protocol_state.managers {
            manager.overview(u32::from(open));
        }
    }

    if !protocol_state.toplevels.is_empty() {
        let mut windows = HashMap::new();
        niri.layout.with_windows(|mapped, _, workspace, layout| {
            let info = WindowInfo {
                id: mapped.id().get(),
                workspace: workspace.map_or(0, WorkspaceId::get),
                floating: mapped.is_floating(),
                urgent: mapped.is_urgent(),
                layout,
            };
            windows.insert(mapped.toplevel().wl_surface().clone(), info);
        });
        let surfaces: HashMap<&ZwlrForeignToplevelHandleV1, &WlSurface> =
            niri.foreign_toplevel_state.wlr_handles().collect();
        for (object, extension) in &mut protocol_state.toplevels {
            let Some(info) = surfaces
                .get(&extension.handle)
                .and_then(|surface| windows.get(*surface))
            else {
                continue;
            };
            if extension.sent.as_ref() != Some(info) {
                send_window(object, extension.sent.as_ref(), info);
                extension.sent = Some(info.clone());
            }
        }
    }

    if !protocol_state.workspaces.is_empty() {
        let focused = niri.layout.active_workspace().map(|ws| ws.id());
        let infos: HashMap<WorkspaceId, WorkspaceInfo> = niri
            .layout
            .workspaces()
            .map(|(_, _, ws)| {
                let info = WorkspaceInfo {
                    id: ws.id().get(),
                    focused: Some(ws.id()) == focused,
                    active_window: ws.active_window().map_or(0, |window| window.id().get()),
                };
                (ws.id(), info)
            })
            .collect();
        let ids: HashMap<&ExtWorkspaceHandleV1, WorkspaceId> =
            niri.ext_workspace_state.workspace_handles().collect();
        for (object, extension) in &mut protocol_state.workspaces {
            let Some(info) = ids.get(&extension.handle).and_then(|id| infos.get(id)) else {
                continue;
            };
            if extension.sent.as_ref() != Some(info) {
                send_workspace(object, extension.sent.as_ref(), info);
                extension.sent = Some(*info);
            }
        }
    }
}

/// Whether `field` changed since `sent`, or nothing was sent yet.
fn differs<I, T: PartialEq>(sent: Option<&I>, info: &I, field: impl Fn(&I) -> T) -> bool {
    sent.is_none_or(|sent| field(sent) != field(info))
}

fn send_window(object: &CanopaNiriToplevelV1, sent: Option<&WindowInfo>, info: &WindowInfo) {
    if sent.is_none() {
        let (hi, lo) = split_id(info.id);
        object.id(hi, lo);
    }
    if differs(sent, info, |info| info.workspace) {
        let (hi, lo) = split_id(info.workspace);
        object.workspace(hi, lo);
    }
    if differs(sent, info, |info| {
        let layout = &info.layout;
        (
            info.floating,
            info.urgent,
            layout.in_scratchpad,
            layout.column_display,
            layout.is_hidden_tab,
        )
    }) {
        let mut state = canopa_niri_toplevel_v1::State::empty();
        state.set(canopa_niri_toplevel_v1::State::Floating, info.floating);
        state.set(canopa_niri_toplevel_v1::State::Urgent, info.urgent);
        state.set(
            canopa_niri_toplevel_v1::State::Scratchpad,
            info.layout.in_scratchpad,
        );
        state.set(
            canopa_niri_toplevel_v1::State::Tabbed,
            info.layout.column_display == Some(ColumnDisplay::Tabbed),
        );
        state.set(
            canopa_niri_toplevel_v1::State::HiddenTab,
            info.layout.is_hidden_tab,
        );
        object.state(state);
    }
    if differs(sent, info, |info| info.layout.pinned) {
        object.pinned(match info.layout.pinned {
            None => canopa_niri_toplevel_v1::PinSide::None,
            Some(PinSide::Left) => canopa_niri_toplevel_v1::PinSide::Left,
            Some(PinSide::Right) => canopa_niri_toplevel_v1::PinSide::Right,
        });
    }
    if differs(sent, info, |info| {
        let layout = &info.layout;
        (
            layout.pos_in_scrolling_layout,
            layout.tile_size,
            layout.window_size,
        )
    }) {
        let (column, tile) = info.layout.pos_in_scrolling_layout.unwrap_or((0, 0));
        let (tile_width, tile_height) = info.layout.tile_size;
        let (window_width, window_height) = info.layout.window_size;
        object.layout(
            u32::try_from(column).unwrap_or(u32::MAX),
            u32::try_from(tile).unwrap_or(u32::MAX),
            tile_width,
            tile_height,
            window_width,
            window_height,
        );
    }
    if differs(sent, info, |info| info.layout.tile_pos_in_workspace_view) {
        match info.layout.tile_pos_in_workspace_view {
            Some((x, y)) => object.tile_position(x, y),
            None => object.tile_position_unset(),
        }
    }
    object.done();
}

fn send_workspace(
    object: &CanopaNiriWorkspaceV1,
    sent: Option<&WorkspaceInfo>,
    info: &WorkspaceInfo,
) {
    if sent.is_none() {
        let (hi, lo) = split_id(info.id);
        object.id(hi, lo);
    }
    if differs(sent, info, |info| info.focused) {
        object.focused(u32::from(info.focused));
    }
    if differs(sent, info, |info| info.active_window) {
        let (hi, lo) = split_id(info.active_window);
        object.active_window(hi, lo);
    }
    object.done();
}

impl<D> GlobalDispatch2<CanopaNiriV1, D> for CanopaNiriGlobalData
where
    D: Dispatch<CanopaNiriV1, EmptyData>,
    D: CanopaNiriHandler,
{
    fn bind(
        &self,
        state: &mut D,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<CanopaNiriV1>,
        data_init: &mut DataInit<'_, D>,
    ) {
        let manager = data_init.init(resource, EmptyData);
        let state = state.canopa_niri_state();
        manager.overview(u32::from(state.overview_open));
        state.managers.push(manager);
    }

    fn can_view(&self, client: &Client) -> bool {
        (self.filter)(client)
    }
}

impl<D> Dispatch2<CanopaNiriV1, D> for EmptyData
where
    D: Dispatch<CanopaNiriToplevelV1, EmptyData>,
    D: Dispatch<CanopaNiriWorkspaceV1, EmptyData>,
    D: CanopaNiriHandler,
{
    fn request(
        &self,
        state: &mut D,
        _client: &Client,
        resource: &CanopaNiriV1,
        request: <CanopaNiriV1 as Resource>::Request,
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let state = state.canopa_niri_state();
        match request {
            canopa_niri_v1::Request::Destroy => {
                state.managers.retain(|manager| manager != resource);
            }
            canopa_niri_v1::Request::GetToplevel { id, toplevel } => {
                let object = data_init.init(id, EmptyData);
                let extension = Extension {
                    handle: toplevel,
                    sent: None,
                };
                state.toplevels.insert(object, extension);
            }
            canopa_niri_v1::Request::GetWorkspace { id, workspace } => {
                let object = data_init.init(id, EmptyData);
                let extension = Extension {
                    handle: workspace,
                    sent: None,
                };
                state.workspaces.insert(object, extension);
            }
            _ => unreachable!(),
        }
    }

    fn destroyed(&self, state: &mut D, _client: ClientId, resource: &CanopaNiriV1) {
        let state = state.canopa_niri_state();
        state.managers.retain(|manager| manager != resource);
    }
}

impl<D> Dispatch2<CanopaNiriToplevelV1, D> for EmptyData
where
    D: CanopaNiriHandler,
{
    fn request(
        &self,
        _state: &mut D,
        _client: &Client,
        _resource: &CanopaNiriToplevelV1,
        request: <CanopaNiriToplevelV1 as Resource>::Request,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            canopa_niri_toplevel_v1::Request::Destroy => (),
            _ => unreachable!(),
        }
    }

    fn destroyed(&self, state: &mut D, _client: ClientId, resource: &CanopaNiriToplevelV1) {
        state.canopa_niri_state().toplevels.remove(resource);
    }
}

impl<D> Dispatch2<CanopaNiriWorkspaceV1, D> for EmptyData
where
    D: CanopaNiriHandler,
{
    fn request(
        &self,
        _state: &mut D,
        _client: &Client,
        _resource: &CanopaNiriWorkspaceV1,
        request: <CanopaNiriWorkspaceV1 as Resource>::Request,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            canopa_niri_workspace_v1::Request::Destroy => (),
            _ => unreachable!(),
        }
    }

    fn destroyed(&self, state: &mut D, _client: ClientId, resource: &CanopaNiriWorkspaceV1) {
        state.canopa_niri_state().workspaces.remove(resource);
    }
}
