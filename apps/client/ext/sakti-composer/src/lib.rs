//! Native styling scoped to shared multiline chat composers.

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
    pub fn integrate_surface(input_id: String, light: String, dark: String) {
        #[cfg(target_os = "linux")]
        linux::integrate_surface(input_id, light, dark);
        #[cfg(not(target_os = "linux"))]
        let _ = (input_id, light, dark);
    }

    /// Remove the style after the last composer using this input ID unmounts.
    pub fn remove_surface(input_id: String) {
        #[cfg(target_os = "linux")]
        linux::remove_surface(input_id);
        #[cfg(not(target_os = "linux"))]
        let _ = input_id;
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{cell::RefCell, collections::HashMap};

    use gtk4::{self as gtk, gdk, glib};

    thread_local! {
        static SURFACES: RefCell<HashMap<String, Surface>> = RefCell::default();
    }

    struct Surface {
        display: gdk::Display,
        provider: gtk::CssProvider,
        users: usize,
    }

    pub(super) fn integrate_surface(input_id: String, light: String, dark: String) {
        if !gtk::is_initialized()
            || !input_id.starts_with(|c: char| c.is_ascii_alphabetic())
            || !input_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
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
            SURFACES.with_borrow_mut(|surfaces| {
                if let Some(surface) = surfaces.get_mut(&input_id) {
                    surface.users += 1;
                    return;
                }

                // NSH maps the input's testID to the GTK widget name on its host.
                // GTK user styles can otherwise paint an opaque text node over that host.
                let provider = gtk::CssProvider::new();
                provider.load_from_string(&format!(
                    "
                #{input_id} scrolledwindow, #{input_id} textview, #{input_id} textview > text {{
                    background: transparent;
                }}
                .nsh-light #{input_id} textview, .nsh-light #{input_id} textview > text {{
                    color: {light};
                    caret-color: {light};
                }}
                .nsh-dark #{input_id} textview, .nsh-dark #{input_id} textview > text {{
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
                surfaces.insert(
                    input_id,
                    Surface {
                        display,
                        provider,
                        users: 1,
                    },
                );
            });
        });
    }

    pub(super) fn remove_surface(input_id: String) {
        if !gtk::is_initialized() {
            return;
        }
        glib::idle_add_once(move || {
            SURFACES.with_borrow_mut(|surfaces| {
                let Some(surface) = surfaces.get_mut(&input_id) else {
                    return;
                };
                surface.users -= 1;
                if surface.users == 0 {
                    let surface = surfaces.remove(&input_id).expect("registered surface");
                    gtk::style_context_remove_provider_for_display(
                        &surface.display,
                        &surface.provider,
                    );
                }
            });
        });
    }
}
