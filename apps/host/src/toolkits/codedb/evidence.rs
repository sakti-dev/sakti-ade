//! Shared evidence filtering for exact Verify reads and pinned index projections.

pub(crate) fn safe_text(text: &str) -> bool {
    let v = text.to_lowercase();
    !v.contains('\0')
        && ![
            "-----begin ",
            "authorization:",
            "bearer ",
            "api_key=",
            "api_key:",
            "password=",
            "token=",
            "sk-proj-",
            "ghp_",
            "file://",
            "private_key=",
        ]
        .iter()
        .any(|s| v.contains(*s))
        && !v
            .split_whitespace()
            .any(|s| s.contains("://") && s.contains('@'))
}

// Model-selected paths follow the stricter visible-source policy, not the
// broader policy for a human attaching a known hidden workflow document.
pub(crate) fn allowed_path(path: &str) -> bool {
    if path.len() > 512
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || !safe_text(path)
    {
        return false;
    }
    path.to_ascii_lowercase().split('/').all(|part| {
        let ext = part.rsplit_once('.').map_or("", |(_, ext)| ext);
        let config = matches!(
            ext,
            "ini" | "cfg" | "conf" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "properties"
        ) && (part.starts_with("config.")
            || part.starts_with("settings.")
            || part.starts_with("appsettings.")
            || part.contains(".local."));
        !config
            && !part.is_empty()
            && part.trim() == part
            && !part.starts_with(['.', '~'])
            && !part.starts_with("id_")
            && !part.starts_with("auth.")
            && ![
                "secret",
                "credential",
                "password",
                "token",
                "api_key",
                "api-key",
                "apikey",
                "private_key",
            ]
            .iter()
            .any(|marker| part.contains(*marker))
            && !matches!(part, "config" | "passwd" | "kubeconfig")
            && !matches!(
                ext,
                "env"
                    | "tfstate"
                    | "pem"
                    | "der"
                    | "key"
                    | "p8"
                    | "p12"
                    | "pfx"
                    | "kdbx"
                    | "jks"
                    | "crt"
                    | "cer"
                    | "sqlite"
                    | "sqlite3"
                    | "db"
            )
    })
}
