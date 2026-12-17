use std::{env, net::SocketAddr, path::PathBuf};

use sakti_protocol::DEFAULT_HOST_ADDR;

const HOST_ADDR_ENV: &str = "SAKTI_HOST_ADDR";

pub(crate) fn listen_addr() -> Result<SocketAddr, String> {
    match env::var(HOST_ADDR_ENV) {
        Ok(value) => parse_listen_addr(&value),
        Err(env::VarError::NotPresent) => parse_listen_addr(DEFAULT_HOST_ADDR),
        Err(env::VarError::NotUnicode(_)) => Err(format!("{HOST_ADDR_ENV} must be valid UTF-8")),
    }
}

pub(crate) fn parse_listen_addr(value: &str) -> Result<SocketAddr, String> {
    let address: SocketAddr = value.parse().map_err(|error| {
        format!("{HOST_ADDR_ENV} must be a numeric IP address and port: {error}")
    })?;
    if !address.ip().is_loopback() {
        return Err(format!("{HOST_ADDR_ENV} must be a loopback address"));
    }
    Ok(address)
}

pub(crate) struct StoragePaths {
    pub(crate) data: PathBuf,
    pub(crate) log: Option<PathBuf>,
}

pub(crate) fn storage_paths() -> Result<StoragePaths, String> {
    if let Some(path) = env::var_os("SAKTI_HOST_DATA_DIR") {
        if path.is_empty() {
            return Err("SAKTI_HOST_DATA_DIR must not be empty".into());
        }
        let data = std::path::absolute(path)
            .map_err(|error| format!("Could not resolve Host data path: {error}"))?;
        return Ok(StoragePaths { data, log: None });
    }
    let root = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("Set SAKTI_HOST_DATA_DIR or an absolute HOME")?
        .join(".sakti");
    Ok(StoragePaths {
        data: root.join("host"),
        log: Some(root.join("logs/host.ndjson")),
    })
}

#[cfg(test)]
mod tests {
    use super::parse_listen_addr;

    #[test]
    fn accepts_numeric_loopback_addresses() {
        for value in ["127.0.0.1:0", "127.0.0.2:47735", "[::1]:47735"] {
            assert!(parse_listen_addr(value).is_ok(), "{value}");
        }
    }

    #[test]
    fn rejects_other_addresses_and_invalid_values() {
        for value in [
            "0.0.0.0:47735",
            "[::]:47735",
            "192.0.2.1:47735",
            "localhost:47735",
            "127.0.0.1",
            "",
        ] {
            let error = parse_listen_addr(value).expect_err(value);
            assert!(error.contains("SAKTI_HOST_ADDR"), "{error}");
        }
    }
}
