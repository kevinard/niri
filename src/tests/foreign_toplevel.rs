use std::sync::{Arc, Mutex};

use smithay::reexports::wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use smithay::reexports::wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{event_created_child, Connection, Dispatch, Proxy as _, QueueHandle};

use super::client::{ClientId, State};
use super::*;

/// The wlr handles one test client received, behind its own registry.
#[derive(Default)]
struct Observer {
    toplevels: Mutex<Vec<ZwlrForeignToplevelHandleV1>>,
}

#[derive(Default)]
struct Handle {
    title: Option<String>,
    parent: Option<ZwlrForeignToplevelHandleV1>,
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
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            if interface == ZwlrForeignToplevelManagerV1::interface().name {
                registry.bind::<ZwlrForeignToplevelManagerV1, _, _>(name, 3, qh, observer.clone());
            }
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
        _qh: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            observer.toplevels.lock().unwrap().push(toplevel);
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, Mutex::<Handle>::default()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, Mutex<Handle>> for State {
    fn event(
        _state: &mut Self,
        _handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        data: &Mutex<Handle>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut data = data.lock().unwrap();
        match event {
            zwlr_foreign_toplevel_handle_v1::Event::Title { title } => data.title = Some(title),
            zwlr_foreign_toplevel_handle_v1::Event::Parent { parent } => data.parent = parent,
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
    (id, observer)
}

fn handle_data(handle: &ZwlrForeignToplevelHandleV1) -> &Mutex<Handle> {
    handle.data::<Mutex<Handle>>().unwrap()
}

/// The title of the parent of the window titled `title`, as the observer sees it.
fn parent_title(observer: &Observer, title: &str) -> Option<String> {
    let toplevels = observer.toplevels.lock().unwrap();
    let handle = toplevels
        .iter()
        .find(|handle| handle_data(handle).lock().unwrap().title.as_deref() == Some(title))
        .unwrap();
    let parent = handle_data(handle).lock().unwrap().parent.clone()?;
    let title = handle_data(&parent).lock().unwrap().title.clone();
    title
}

fn create_window(f: &mut Fixture, id: ClientId, title: &str) -> (WlSurface, XdgToplevel) {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    let toplevel = window.xdg_toplevel.clone();
    window.set_title(title);
    window.commit();
    f.roundtrip(id);
    (surface, toplevel)
}

fn map_window(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let window = f.client(id).window(surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    f.double_roundtrip(id);
}

#[test]
fn wlr_handles_report_their_parent() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let app = f.add_client();

    let (parent_surface, parent) = create_window(&mut f, app, "parent");
    map_window(&mut f, app, &parent_surface);
    let (child_surface, _) = create_window(&mut f, app, "child");
    map_window(&mut f, app, &child_surface);
    f.client(app)
        .window(&child_surface)
        .set_parent(Some(&parent));
    f.roundtrip(app);

    // Bound after both windows exist, so the child's handle may be created before its parent's.
    let (id, observer) = observe(&mut f);
    assert_eq!(parent_title(&observer, "child").as_deref(), Some("parent"));
    assert_eq!(parent_title(&observer, "parent"), None);

    f.client(app).window(&child_surface).set_parent(None);
    f.roundtrip(app);
    f.double_roundtrip(id);
    assert_eq!(parent_title(&observer, "child"), None);
}

#[test]
fn wlr_parent_is_unset_until_the_parent_is_mapped() {
    let mut f = Fixture::new();
    f.add_output(1, (1280, 720));
    let app = f.add_client();
    let (id, observer) = observe(&mut f);

    let (parent_surface, parent) = create_window(&mut f, app, "parent");
    let (child_surface, _) = create_window(&mut f, app, "child");
    f.client(app)
        .window(&child_surface)
        .set_parent(Some(&parent));
    map_window(&mut f, app, &child_surface);
    f.double_roundtrip(id);
    assert_eq!(parent_title(&observer, "child"), None);

    map_window(&mut f, app, &parent_surface);
    f.double_roundtrip(id);
    assert_eq!(parent_title(&observer, "child").as_deref(), Some("parent"));
}
