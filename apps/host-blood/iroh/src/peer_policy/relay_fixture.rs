//! Isolated test relay built from the pinned Iroh relay server crate.
//!
//! The fixture binds only loopback with an OS-assigned port and serves plain
//! HTTP for the local WebSocket relay. It requires no public relay, external
//! machine, or certificate configuration. Iroh's end-to-end QUIC authentication
//! between endpoints is unchanged.

use std::{net::Ipv4Addr, sync::Arc};

use anyhow::{Context, Result};
use iroh::RelayUrl;
use iroh_relay::{
    RelayConfig, RelayMap,
    server::{AllowAll, RelayConfig as ServerRelayConfig, RelayUrls, Server, ServerConfig},
};

/// A running loopback-only Iroh relay server.
pub struct TestRelay {
    url: RelayUrl,
    relay_map: RelayMap,
    server: Option<Server>,
}

impl TestRelay {
    /// Starts an isolated relay on `127.0.0.1:0` using the pinned Iroh stack.
    pub async fn start() -> Result<Self> {
        // Pre-bind the HTTP listener so protocol v3 can advertise the exact
        // relay URL clients dial.
        let http_listener =
            std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context("bind relay listener")?;
        let mut relay =
            ServerRelayConfig::from_http_listener(http_listener).context("configure relay HTTP")?;
        let advertised = format!("http://{}", relay.http_bind_addr);
        let relay_url: RelayUrl = advertised.parse().context("parse relay URL")?;
        relay.key_cache_capacity = Some(1024);
        relay.access = Arc::new(AllowAll);
        relay.relay_urls =
            Some(RelayUrls::new([relay_url.clone()]).context("configure relay URLs")?);

        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        config.quic = None;
        let server = Server::spawn(config).await.context("spawn test relay")?;
        let http_addr = server
            .http_addr()
            .context("test relay has no HTTP address")?;
        let url: RelayUrl = format!("http://{http_addr}")
            .parse()
            .context("parse bound relay URL")?;
        let relay_map: RelayMap = RelayConfig::new(url.clone(), None).into();

        Ok(Self {
            url,
            relay_map,
            server: Some(server),
        })
    }

    /// Returns the relay URL clients and the Host configure.
    pub fn url(&self) -> &RelayUrl {
        &self.url
    }

    /// Returns the client relay map for the isolated relay.
    #[allow(dead_code)]
    pub fn relay_map(&self) -> RelayMap {
        self.relay_map.clone()
    }

    /// Shuts the relay server down cleanly.
    #[allow(dead_code)]
    pub async fn shutdown(mut self) -> Result<()> {
        if let Some(server) = self.server.take() {
            server.shutdown().await.context("shutdown test relay")?;
        }
        Ok(())
    }
}
