//! Isolated test relay built from the pinned Iroh relay server crate.
//!
//! The fixture binds only the requested address (loopback by default) with an
//! OS-assigned port. The plain HTTP variant serves the local WebSocket relay.
//! The TLS variant serves HTTPS with a locally generated CA and leaf
//! certificate, and exposes the CA certificate DER as the client trust root so
//! ordinary rustls certificate and SAN verification remains in force. Iroh's
//! end-to-end QUIC authentication between endpoints is unchanged.

use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener},
    sync::Arc,
};

use anyhow::{Context, Result};
use iroh::RelayUrl;
use iroh_relay::{
    RelayConfig, RelayMap,
    server::{
        AllowAll, CertConfig, RelayConfig as ServerRelayConfig, RelayUrls, Server, ServerConfig,
        TlsConfig,
    },
};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

/// A running isolated Iroh relay server.
pub struct TestRelay {
    url: RelayUrl,
    relay_map: RelayMap,
    trust_root_der: Option<Vec<u8>>,
    server: Option<Server>,
}

impl TestRelay {
    /// Starts an isolated plain HTTP relay on `127.0.0.1:0` using the pinned
    /// Iroh stack.
    pub async fn start() -> Result<Self> {
        Self::start_http((Ipv4Addr::LOCALHOST, 0).into()).await
    }

    /// Starts an isolated plain HTTP relay on an explicit socket address.
    pub async fn start_http(bind: SocketAddr) -> Result<Self> {
        // Pre-bind the HTTP listener so protocol v3 can advertise the exact
        // relay URL clients dial.
        let listener = TcpListener::bind(bind).context("bind relay listener")?;
        let advertised = listener.local_addr().context("read relay address")?;
        let relay =
            ServerRelayConfig::from_http_listener(listener).context("configure relay HTTP")?;
        Self::spawn(relay, format!("http://{advertised}"), None).await
    }

    /// Starts an isolated HTTPS relay on `127.0.0.1:0` with a generated test
    /// CA and leaf certificate.
    #[allow(dead_code)]
    pub async fn start_tls() -> Result<Self> {
        Self::start_tls_on((Ipv4Addr::LOCALHOST, 0).into(), &[]).await
    }

    /// Starts an isolated HTTPS relay on an explicit socket address.
    ///
    /// The generated leaf certificate is valid for `localhost`, the bound IP,
    /// and every name in `extra_san_names`. The returned trust root is the DER
    /// encoded test CA certificate that signed it.
    pub async fn start_tls_on(bind: SocketAddr, extra_san_names: &[String]) -> Result<Self> {
        let https_listener = TcpListener::bind(bind).context("bind TLS relay listener")?;
        let advertised = https_listener
            .local_addr()
            .context("read TLS relay address")?;
        let mut san_names = vec!["localhost".to_string(), advertised.ip().to_string()];
        san_names.extend(extra_san_names.iter().cloned());
        san_names.sort();
        san_names.dedup();
        let (server_config, trust_root_der) = tls_server_config(&san_names)?;
        let tls =
            TlsConfig::from_https_listener(https_listener, CertConfig::Manual { server_config })
                .context("configure relay HTTPS")?;

        // TLS mode serves the captive portal endpoints on a separate plain HTTP
        // listener. Keep it loopback-only with an OS-assigned port.
        let http_listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context("bind relay HTTP side listener")?;
        let mut relay = ServerRelayConfig::from_http_listener(http_listener)
            .context("configure relay HTTP side listener")?;
        relay.tls = Some(tls);
        Self::spawn(relay, format!("https://{advertised}"), Some(trust_root_der)).await
    }

    async fn spawn(
        mut relay: ServerRelayConfig,
        advertised: String,
        trust_root_der: Option<Vec<u8>>,
    ) -> Result<Self> {
        let relay_url: RelayUrl = advertised.parse().context("parse relay URL")?;
        relay.key_cache_capacity = Some(1024);
        relay.access = Arc::new(AllowAll);
        relay.relay_urls =
            Some(RelayUrls::new([relay_url.clone()]).context("configure relay URLs")?);

        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        config.quic = None;
        let server = Server::spawn(config).await.context("spawn test relay")?;
        let bound = if trust_root_der.is_some() {
            server
                .https_addr()
                .context("TLS test relay has no HTTPS address")?
        } else {
            server
                .http_addr()
                .context("test relay has no HTTP address")?
        };
        let scheme = if trust_root_der.is_some() {
            "https"
        } else {
            "http"
        };
        let url: RelayUrl = format!("{scheme}://{bound}")
            .parse()
            .context("parse bound relay URL")?;
        let relay_map: RelayMap = RelayConfig::new(url.clone(), None).into();

        Ok(Self {
            url,
            relay_map,
            trust_root_der,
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

    /// Returns the DER encoded test CA certificate for the HTTPS variant.
    pub fn trust_root_der(&self) -> Option<&[u8]> {
        self.trust_root_der.as_deref()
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

fn tls_server_config(san_names: &[String]) -> Result<(rustls::ServerConfig, Vec<u8>)> {
    let mut ca_params = CertificateParams::default();
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "Sakti Iroh test relay CA");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
    ];
    let ca_key = KeyPair::generate().context("generate test relay CA key")?;
    let ca_cert = ca_params
        .clone()
        .self_signed(&ca_key)
        .context("issue test relay CA certificate")?;
    let issuer = Issuer::new(ca_params, ca_key);

    let mut leaf_params =
        CertificateParams::new(san_names.to_vec()).context("configure test relay SANs")?;
    leaf_params
        .distinguished_name
        .push(DnType::CommonName, "Sakti Iroh test relay");
    leaf_params.is_ca = IsCa::NoCa;
    leaf_params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_key = KeyPair::generate().context("generate test relay leaf key")?;
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &issuer)
        .context("issue test relay leaf certificate")?;

    let certs = vec![leaf_cert.der().clone(), ca_cert.der().clone()];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
    let server_config =
        rustls::ServerConfig::builder_with_provider(iroh_relay::tls::default_provider())
            .with_safe_default_protocol_versions()
            .context("configure test relay TLS versions")?
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .context("configure test relay TLS certificate")?;
    Ok((server_config, ca_cert.der().as_ref().to_vec()))
}
