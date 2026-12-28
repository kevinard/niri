use std::sync::{Arc, Mutex};

use canopa_niri_protocol::client::canopa_niri_toplevel_v1::{self, CanopaNiriToplevelV1};
use canopa_niri_protocol::client::canopa_niri_v1::{self, CanopaNiriV1};
use canopa_niri_protocol::client::canopa_niri_workspace_v1::{self, CanopaNiriWorkspaceV1};
use canopa_niri_protocol::join_id;
use niri_config::Action;
use smithay::backend::input::InputTime;
use smithay::reexports::wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
    ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
    ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
};
use smithay::reexports::wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy as _, QueueHandle};

use super::client::{ClientId, State};
use super::*;

/// What a shell-like test client received, behind its own registry.
#[derive(Default)]
struct Observer {
    canopa: Mutex<Option<CanopaNiriV1>>,
    windows: Mutex<Vec<Arc<Mutex<Window>>>>,
    workspaces: Mutex<Vec<Arc<Mutex<Workspace>>>>,
    overview: Mutex<Option<bool>>,
    labels_clicked: Mutex<Vec<u64>>,
}

/// One window as the extension reports it, updated on `done`.
#[derive(Default, Clone)]
struct Window {
    pending: WindowState,
    current: WindowState,
}

#[derive(Default, Clone, PartialEq, Debug)]
struct WindowState {
    id: u64,
    workspace: u64,
    floating: bool,
    tabbed: bool,
    hidden_tab: bool,
    column: u32,
    tile: u32,
    positioned: bool,
}

#[derive(Default, Clone)]
struct Workspace {
    pending: WorkspaceState,
    current: WorkspaceState,
}

#[derive(Default, Clone, PartialEq, Debug)]
struct WorkspaceState {
    id: u64,
    focused: bool,
    active_window: u64,
}

impl Dispatch<WlRegistry, Arc<Observer>> for State {
    fn event(
        _state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        observer: &Arc<Observer>,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name, interface, ..
        } = event
        else {
            return;
        };
        if interface == CanopaNiriV1::interface().name {
            let canopa = registry.bind::<CanopaNiriV1, _, _>(name, 1, qh, observer.clone());
            *observer.canopa.lock().unwrap() = Some(canopa);
        } else if interface == ZwlrForeignToplevelManagerV1::interface().name {
            registry.bind::<ZwlrForeignToplevelManagerV1, _, _>(name, 3, qh, observer.clone());
        } else if interface == ExtWorkspaceManagerV1::interface().name {
            registry.bind::<ExtWorkspaceManagerV1, _, _>(name, 1, qh, observer.clone());
        }
    }
}

impl Dispatch<CanopaNiriV1, Arc<Observer>> for State {
    fn event(
        _state: &mut Self,
        _manager: &CanopaNiriV1,
        event: canopa_niri_v1::Event,
        observer: &Arc<Observer>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            canopa_niri_v1::Event::Overview { open } => {
                *observer.overview.lock().unwrap() = Some(open != 0);
            }
            canopa_niri_v1::Event::WorkspaceLabelClicked { id_hi, id_lo } => {
                observer
                    .labels_clicked
                    .lock()
                    .unwrap()
                    .push(join_id(id_hi, id_lo));
            }
            _ => (),
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, Arc<Observer>> for State {
    fn event(
        _state: &mut Self,
        _manager: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        observer: &Arc<Observer>,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            let window = Arc::new(Mutex::new(Window::default()));
            let canopa = observer.canopa.lock().unwrap();
            canopa
                .as_ref()
                .unwrap()
                .get_toplevel(&toplevel, qh, window.clone());
            observer.windows.lock().unwrap().push(window);
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        _state: &mut Self,
        _handle: &ZwlrForeignToplevelHandleV1,
        _event: zwlr_foreign_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<CanopaNiriToplevelV1, Arc<Mutex<Window>>> for State {
    fn event(
        _state: &mut Self,
        _object: &CanopaNiriToplevelV1,
        event: canopa_niri_toplevel_v1::Event,
        window: &Arc<Mutex<Window>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut window = window.lock().unwrap();
        let pending = &mut window.pending;
        match event {
            canopa_niri_toplevel_v1::Event::Id { id_hi, id_lo } => {
                pending.id = join_id(id_hi, id_lo)
            }
            canopa_niri_toplevel_v1::Event::Workspace { id_hi, id_lo } => {
                pending.workspace = join_id(id_hi, id_lo)
            }
            canopa_niri_toplevel_v1::Event::State { state } => {
                let state = state.into_result().unwrap();
                pending.floating = state.contains(canopa_niri_toplevel_v1::State::Floating);
                pending.tabbed = state.contains(canopa_niri_toplevel_v1::State::Tabbed);
                pending.hidden_tab = state.contains(canopa_niri_toplevel_v1::State::HiddenTab);
            }
            canopa_niri_toplevel_v1::Event::Layout { column, tile, .. } => {
                pending.column = column;
                pending.tile = tile;
            }
            canopa_niri_toplevel_v1::Event::TilePosition { .. } => pending.positioned = true,
            canopa_niri_toplevel_v1::Event::TilePositionUnset => pending.positioned = false,
            canopa_niri_toplevel_v1::Event::Done => window.current = window.pending.clone(),
            _ => (),
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, Arc<Observer>> for State {
    fn event(
        _state: &mut Self,
        _manager: &ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        observer: &Arc<Observer>,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_workspace_manager_v1::Event::Workspace { workspace } = event {
            let data = Arc::new(Mutex::new(Workspace::default()));
            let canopa = observer.canopa.lock().unwrap();
            canopa
                .as_ref()
                .unwrap()
                .get_workspace(&workspace, qh, data.clone());
            observer.workspaces.lock().unwrap().push(data);
        }
    }

    event_created_child!(State, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for State {
    fn event(
        _state: &mut Self,
        _group: &ExtWorkspaceGroupHandleV1,
        _event: ext_workspace_group_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for State {
    fn event(
        _state: &mut Self,
        _workspace: &ExtWorkspaceHandleV1,
        _event: ext_workspace_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<CanopaNiriWorkspaceV1, Arc<Mutex<Workspace>>> for State {
    fn event(
        _state: &mut Self,
        _object: &CanopaNiriWorkspaceV1,
        event: canopa_niri_workspace_v1::Event,
        workspace: &Arc<Mutex<Workspace>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut workspace = workspace.lock().unwrap();
        let pending = &mut workspace.pending;
        match event {
            canopa_niri_workspace_v1::Event::Id { id_hi, id_lo } => {
                pending.id = join_id(id_hi, id_lo)
            }
            canopa_niri_workspace_v1::Event::Focused { focused } => pending.focused = focused != 0,
            canopa_niri_workspace_v1::Event::ActiveWindow { id_hi, id_lo } => {
                pending.active_window = join_id(id_hi, id_lo)
            }
            canopa_niri_workspace_v1::Event::Done => workspace.current = workspace.pending.clone(),
            _ => (),
        }
    }
}

fn observe(f: &mut Fixture) -> (ClientId, Arc<Observer>) {
    let id = f.add_client();
    let observer = Arc::new(Observer::default());
    let client = f.client(id);
    client.display.get_registry(&client.qh, observer.clone());
    f.double_roundtrip(id);
    f.double_roundtrip(id);
    (id, observer)
}

fn open_window(f: &mut Fixture, app: ClientId) {
    let window = f.client(app).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(app);
    let window = f.client(app).window(&surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    f.double_roundtrip(app);
}

fn windows(observer: &Observer) -> Vec<WindowState> {
    let mut windows: Vec<_> = (observer.windows.lock().unwrap().iter())
        .map(|window| window.lock().unwrap().current.clone())
        .collect();
    windows.sort_by_key(|window| window.id);
    windows
}

fn workspaces(observer: &Observer) -> Vec<WorkspaceState> {
    let mut workspaces: Vec<_> = (observer.workspaces.lock().unwrap().iter())
        .map(|workspace| workspace.lock().unwrap().current.clone())
        .collect();
    workspaces.sort_by_key(|workspace| workspace.id);
    workspaces
}

/// Niri's id for each mapped window, in id order.
fn niri_window_ids(f: &mut Fixture) -> Vec<u64> {
    let mut ids: Vec<_> = (f.niri().layout.windows())
        .map(|(_, mapped)| mapped.id().get())
        .collect();
    ids.sort();
    ids
}

#[test]
fn toplevels_report_niri_ids_workspaces_and_columns() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let app = f.add_client();
    open_window(&mut f, app);
    let (shell, observer) = observe(&mut f);
    open_window(&mut f, app);
    f.double_roundtrip(shell);

    let ids = niri_window_ids(&mut f);
    let workspace = f.niri().layout.active_workspace().unwrap().id().get();
    let tiled = |id, column| WindowState {
        id,
        workspace,
        floating: false,
        tabbed: false,
        hidden_tab: false,
        column,
        tile: 1,
        positioned: true,
    };
    assert_eq!(windows(&observer), [tiled(ids[0], 1), tiled(ids[1], 2)]);

    // Only the focused column shows its window as a tab.
    f.niri_state()
        .do_action(Action::ToggleColumnTabbedDisplay, false, InputTime::now());
    f.double_roundtrip(shell);
    let tabbed = WindowState {
        tabbed: true,
        ..tiled(ids[1], 2)
    };
    assert_eq!(windows(&observer), [tiled(ids[0], 1), tabbed]);

    f.niri_state()
        .do_action(Action::ToggleWindowFloating, false, InputTime::now());
    f.double_roundtrip(shell);
    let floating = WindowState {
        floating: true,
        column: 0,
        tile: 0,
        ..tiled(ids[1], 0)
    };
    assert_eq!(windows(&observer), [tiled(ids[0], 1), floating]);
}

#[test]
fn workspaces_report_niri_ids_focus_and_active_window() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let (shell, observer) = observe(&mut f);
    let app = f.add_client();
    open_window(&mut f, app);
    f.double_roundtrip(shell);

    let window = niri_window_ids(&mut f)[0];
    let ids: Vec<_> = (f.niri().layout.workspaces())
        .map(|(_, _, ws)| ws.id().get())
        .collect();
    // The window's workspace and the empty one below it.
    assert_eq!(
        workspaces(&observer),
        [
            WorkspaceState {
                id: ids[0],
                focused: true,
                active_window: window,
            },
            WorkspaceState {
                id: ids[1],
                focused: false,
                active_window: 0,
            },
        ]
    );

    f.niri_state()
        .do_action(Action::FocusWorkspaceDown, false, InputTime::now());
    f.double_roundtrip(shell);
    let focused: Vec<_> = workspaces(&observer)
        .into_iter()
        .map(|ws| ws.focused)
        .collect();
    assert_eq!(focused, [false, true]);
}

#[test]
fn overview_and_label_clicks_reach_the_shell() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    let (shell, observer) = observe(&mut f);
    assert_eq!(*observer.overview.lock().unwrap(), Some(false));

    f.niri_state()
        .do_action(Action::OpenOverview, false, InputTime::now());
    f.double_roundtrip(shell);
    assert_eq!(*observer.overview.lock().unwrap(), Some(true));

    let workspace = f.niri().layout.active_workspace().unwrap().id().get();
    f.niri()
        .canopa_niri_state
        .workspace_label_clicked(workspace);
    f.double_roundtrip(shell);
    assert_eq!(*observer.labels_clicked.lock().unwrap(), [workspace]);
}
