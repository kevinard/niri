//! Bindings for `canopa-niri-v1.xml`: niri's ids, workspace membership, scrolling layout and
//! overview, attached to wlr-foreign-toplevel-management and ext-workspace handles.
//!
//! Enable `client` or `server` for that side's API.

#![allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables)]
#![allow(non_upper_case_globals, non_snake_case, unused_imports)]
#![allow(missing_docs, clippy::all)]

#[cfg(feature = "client")]
pub mod client {
    use wayland_client;
    use wayland_client::protocol::*;
    use wayland_protocols::ext::workspace::v1::client::*;
    use wayland_protocols_wlr::foreign_toplevel::v1::client::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols::ext::workspace::v1::client::__interfaces::*;
        use wayland_protocols_wlr::foreign_toplevel::v1::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("canopa-niri-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("canopa-niri-v1.xml");
}

#[cfg(feature = "server")]
pub mod server {
    use wayland_protocols::ext::workspace::v1::server::*;
    use wayland_protocols_wlr::foreign_toplevel::v1::server::*;
    use wayland_server;
    use wayland_server::protocol::*;

    pub mod __interfaces {
        use wayland_protocols::ext::workspace::v1::server::__interfaces::*;
        use wayland_protocols_wlr::foreign_toplevel::v1::server::__interfaces::*;
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("canopa-niri-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("canopa-niri-v1.xml");
}

/// Splits a niri id into the two halves the protocol sends.
pub fn split_id(id: u64) -> (u32, u32) {
    ((id >> 32) as u32, id as u32)
}

/// Joins the two halves the protocol sends into a niri id.
pub fn join_id(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}
