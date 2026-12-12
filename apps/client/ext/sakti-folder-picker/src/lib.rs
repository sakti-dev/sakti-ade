//! Narrow native boundary: one confirmed local directory, cancellation, or failure.
use nsh_core::prelude::*;

#[native_module("sakti-folder-picker")]
fn native(registry: &mut Registry) {
    registry.module::<FolderPicker>();
}

/// Result of the native picker. No file contents or generic filesystem API cross this boundary.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FolderChoice {
    pub status: String,
    pub path: Option<String>,
}

impl FolderChoice {
    fn outcome(status: &str) -> Self {
        Self {
            status: status.into(),
            path: None,
        }
    }
}

/// Opens the platform folder chooser without exposing filesystem contents to TSX.
#[module]
pub struct FolderPicker;

#[module]
impl FolderPicker {
    /// Show a Linux folder chooser on the GUI thread. Never reads the directory.
    pub async fn choose() -> FolderChoice {
        #[cfg(target_os = "linux")]
        {
            linux::choose().await
        }
        #[cfg(not(target_os = "linux"))]
        {
            FolderChoice::outcome("unavailable")
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::atomic::{AtomicBool, Ordering};

    use futures_channel::oneshot;
    use gtk4::{self as gtk, gio, glib, prelude::*};

    use super::FolderChoice;

    static OPEN: AtomicBool = AtomicBool::new(false);

    struct OpenGuard;
    impl Drop for OpenGuard {
        fn drop(&mut self) {
            OPEN.store(false, Ordering::Release);
        }
    }

    pub(super) async fn choose() -> FolderChoice {
        if !gtk::is_initialized() {
            return FolderChoice::outcome("unavailable");
        }
        if OPEN.swap(true, Ordering::AcqRel) {
            return FolderChoice::outcome("busy");
        }

        let guard = OpenGuard;
        let (send, receive) = oneshot::channel();
        // NSH's engine need not run on GTK's thread. Attach an idle source to
        // the default GUI loop; unlike invoke(), it cannot run inline here.
        glib::idle_add_once(move || {
            if !gtk::is_initialized_main_thread() {
                let _ = send.send(FolderChoice::outcome("unavailable"));
                return;
            }
            let Some(window) = gio::Application::default()
                .and_then(|app| app.downcast::<gtk::Application>().ok())
                .and_then(|app| app.active_window())
            else {
                let _ = send.send(FolderChoice::outcome("unavailable"));
                return;
            };

            let dialog = gtk::FileDialog::builder()
                .title("Add Project")
                .accept_label("Add Project")
                .modal(true)
                .build();
            dialog.select_folder(Some(&window), None::<&gio::Cancellable>, move |result| {
                let _guard = guard;
                let choice = match result {
                    Ok(file) if file.is_native() => file
                        .path()
                        .filter(|path| path.is_absolute())
                        .and_then(|path| path.into_os_string().into_string().ok())
                        .map(|path| FolderChoice {
                            status: "selected".into(),
                            path: Some(path),
                        })
                        .unwrap_or_else(|| FolderChoice::outcome("not_local")),
                    Ok(_) => FolderChoice::outcome("not_local"),
                    Err(error)
                        if error.matches(gtk::DialogError::Dismissed)
                            || error.matches(gtk::DialogError::Cancelled)
                            || error.matches(gio::IOErrorEnum::Cancelled) =>
                    {
                        FolderChoice::outcome("cancelled")
                    }
                    Err(_) => FolderChoice::outcome("unavailable"),
                };
                let _ = send.send(choice);
            });
        });

        receive
            .await
            .unwrap_or_else(|_| FolderChoice::outcome("unavailable"))
    }
}
