#[cfg(target_os = "linux")]
fn main() -> impl std::process::Termination {
    use nsh_platform_linux::{AppOptions, AppSource, Root, run_app};

    run_app(
        AppSource::Rust(Root::of::<sakti_client::App>()),
        AppOptions {
            title: "Sakti Code".to_owned(),
            app_id: "dev.sakti.code".to_owned(),
            size: (480, 360),
            ..AppOptions::default()
        },
    )
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("Run the Sakti Code desktop binary on Linux, or build the Client root with NSH.");
    std::process::ExitCode::FAILURE
}
