use sakti_codemode_helper::runtime::execute_session;

fn main() {
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| {
            let result = rt.block_on(execute_session(tokio::io::stdin(), tokio::io::stdout()));
            // A blocking Tokio stdin read may outlive the last, flushed frame.
            rt.shutdown_background();
            result
        });
    if let Err(message) = result {
        eprintln!("{}", serde_json::json!({ "error": message }));
        std::process::exit(1);
    }
}
