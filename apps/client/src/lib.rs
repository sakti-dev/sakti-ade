//! Native Shell root shared by the platform launchers.

mod host_connection;

use host_connection::ConnectionStatus;
use nsh_base::{button, theme};
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

#[native_module("sakti/client")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// The first screen checks whether Sakti Host is reachable.
#[component]
pub fn App() -> impl IntoElement {
    let status = signal(ConnectionStatus::Checking);
    // Keep task creation at the root so it follows the window's lifetime.
    let check = move || {
        spawn(async move {
            status.set(host_connection::probe().await);
        });
    };
    check();
    let retry = move || {
        if status.get() != ConnectionStatus::Checking {
            status.set(ConnectionStatus::Checking);
            check();
        }
    };

    app_window()
        .id("main")
        .title("Sakti Code")
        .content(move || {
            view()
                .flex_1()
                .p_safe_area()
                .items_center()
                .justify_center()
                .gap_4()
                .bg(move || theme().background)
                .text_color(move || theme().foreground)
                .child(text("Sakti Code").text_size(px(24.0)))
                .child(text(move || status.get().label()))
                .child(
                    button()
                        .disabled(move || status.get() == ConnectionStatus::Checking)
                        .px_4()
                        .py_3()
                        .rounded(move || theme().radius)
                        .bg(move || theme().primary)
                        .on_press(retry)
                        .child(text("Check again").text_color(move || theme().primary_foreground)),
                )
        })
}
