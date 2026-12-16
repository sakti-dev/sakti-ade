//! Native styling scoped to the Captain and Mission multiline composers.

use nsh_core::prelude::*;

#[native_module("sakti-composer")]
fn native(registry: &mut Registry) {
    registry.module::<ComposerAppearance>();
}

/// Keeps the native multiline editor on the composer's shared surface.
#[module]
pub struct ComposerAppearance;

#[module]
impl ComposerAppearance {
    /// Apply the two theme foregrounds to the GTK editor.
    pub fn integrate_surface(light: String, dark: String) {
        #[cfg(target_os = "linux")]
        linux::integrate_surface(light, dark);
        #[cfg(not(target_os = "linux"))]
        let _ = (light, dark);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::Cell;

    use gtk4::{self as gtk, gdk, glib};

    thread_local! {
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn integrate_surface(light: String, dark: String) {
        if !gtk::is_initialized() {
            return;
        }
        glib::idle_add_once(move || {
            let (Some(display), Ok(light), Ok(dark)) = (
                gdk::Display::default(),
                gdk::RGBA::parse(light),
                gdk::RGBA::parse(dark),
            ) else {
                return;
            };
            if INSTALLED.replace(true) {
                return;
            }

            // NSH maps the input's testID to the GTK widget name on its host.
            // GTK user styles can otherwise paint an opaque text node over that host.
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&format!(
                "
                #plan-message scrolledwindow, #plan-message textview, #plan-message textview > text,
                #specify-message scrolledwindow, #specify-message textview, #specify-message textview > text {{
                    background: transparent;
                }}
                .nsh-light #plan-message textview, .nsh-light #plan-message textview > text,
                .nsh-light #specify-message textview, .nsh-light #specify-message textview > text {{
                    color: {light};
                    caret-color: {light};
                }}
                .nsh-dark #plan-message textview, .nsh-dark #plan-message textview > text,
                .nsh-dark #specify-message textview, .nsh-dark #specify-message textview > text {{
                    color: {dark};
                    caret-color: {dark};
                }}
                ",
            ));
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
            );
        });
    }
}
