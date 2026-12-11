use nsh_core::prelude::fetch;
use sakti_protocol::{DEFAULT_HOST_ADDR, HEALTH_PATH, HealthResponse, PROTOCOL_VERSION};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionStatus {
    Checking,
    Connected,
    Unavailable,
    InvalidResponse,
    IncompatibleVersion,
}

impl ConnectionStatus {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Checking => "Checking connection…",
            Self::Connected => "Host connected",
            Self::Unavailable => "Host unavailable",
            Self::InvalidResponse => "Invalid Host response",
            Self::IncompatibleVersion => "Incompatible Host version",
        }
    }
}

fn decode(status: u16, body: &str) -> ConnectionStatus {
    if status != 200 {
        return ConnectionStatus::Unavailable;
    }
    match serde_json::from_str::<HealthResponse>(body) {
        Ok(response) if response.protocol_version == PROTOCOL_VERSION => {
            ConnectionStatus::Connected
        }
        Ok(_) => ConnectionStatus::IncompatibleVersion,
        Err(_) => ConnectionStatus::InvalidResponse,
    }
}

pub(crate) async fn probe() -> ConnectionStatus {
    let endpoint = format!("http://{DEFAULT_HOST_ADDR}{HEALTH_PATH}");
    match fetch(endpoint).await {
        Ok(response) => decode(response.status(), &response.text()),
        Err(_) => ConnectionStatus::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::{ConnectionStatus, decode};

    #[test]
    fn interprets_health_status() {
        for (http, body, expected) in [
            (
                200,
                r#"{"protocol_version":1,"status":"ok"}"#,
                ConnectionStatus::Connected,
            ),
            (
                200,
                r#"{"protocol_version":2,"status":"ok"}"#,
                ConnectionStatus::IncompatibleVersion,
            ),
            (200, "{}", ConnectionStatus::InvalidResponse),
            (200, "<html>", ConnectionStatus::InvalidResponse),
            (
                200,
                r#"{"protocol_version":1,"status":"unknown"}"#,
                ConnectionStatus::InvalidResponse,
            ),
            (503, "", ConnectionStatus::Unavailable),
        ] {
            assert_eq!(decode(http, body), expected, "{http} {body}");
        }
    }
}
