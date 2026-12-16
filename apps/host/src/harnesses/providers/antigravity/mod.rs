use tokio::process::Command;
pub(super) fn prepare(c: &mut Command) {
    for (k, _) in std::env::vars_os() {
        let s = k.to_string_lossy().to_ascii_uppercase();
        if s.contains("CRASHPAD")
            || s.starts_with("GOOGLE_")
            || s.starts_with("AGY_ACP_")
            || matches!(
                s.as_str(),
                "GEMINI_API_KEY" | "GCLOUD_PROJECT" | "CLOUDSDK_CORE_PROJECT"
            )
        {
            c.env_remove(k);
        }
    }
    c.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
}
