//! Iroh peer admission and endpoint binding policy.
//!
//! [`PeerPolicy::LocalOnly`] preserves the historical loopback-only endpoint:
//! relays are disabled, the endpoint binds `127.0.0.1:0`, and no peer allowlist
//! is consulted. [`PeerPolicy::Remote`] requires an explicit socket bind address
//! and a nonempty allowlist of Iroh [`EndpointId`]s, optionally with one custom
//! relay URL. [`PeerPolicy::RelayOnly`] uses one configured relay URL with no
//! direct IP transport, so clients dial only the relay address. Admission checks
//! the authenticated endpoint ID from the completed Iroh handshake before the
//! caller reads application traffic, on every ALPN.

use std::{
    collections::HashSet,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
#[cfg(test)]
mod relay_fixture;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey,
    endpoint::{Builder, Connection, presets},
    tls::CaTlsConfig,
};

const LOCAL_BIND: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));
const TRUST_ROOT_ENV: &str = "SAKTI_BLOOD_IROH_TRUST_ROOT";

/// Builds a TLS trust configuration that trusts only the supplied DER-encoded
/// test root certificate while keeping ordinary certificate and SAN checks.
pub fn trust_root_from_der(der: Vec<u8>) -> CaTlsConfig {
    CaTlsConfig::custom_roots(std::iter::once(der.into()))
}

/// Loads a DER-encoded test trust root certificate from a file.
pub fn trust_root_from_der_file(path: impl AsRef<Path>) -> Result<CaTlsConfig> {
    let path = path.as_ref();
    let der =
        std::fs::read(path).with_context(|| format!("read Iroh trust root {}", path.display()))?;
    ensure!(
        !der.is_empty(),
        "Iroh trust root {} is empty",
        path.display()
    );
    Ok(trust_root_from_der(der))
}

fn configured_trust_root() -> Result<Option<CaTlsConfig>> {
    match std::env::var_os(TRUST_ROOT_ENV) {
        Some(path) if !path.is_empty() => Ok(Some(trust_root_from_der_file(Path::new(&path))?)),
        _ => Ok(None),
    }
}

/// Policy selecting local-only or explicitly configured remote Iroh access.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PeerPolicy {
    /// The historical loopback-only endpoint with relays disabled.
    #[default]
    LocalOnly,
    /// A remotely reachable endpoint restricted to an explicit peer allowlist.
    Remote(RemotePolicy),
    /// A relay-only endpoint restricted to an explicit peer allowlist.
    ///
    /// No direct IP transport is configured, so the endpoint cannot advertise or
    /// accept a direct address. The configured relay URL is the only transport.
    RelayOnly(RelayPolicy),
}

/// Validated configuration for [`PeerPolicy::Remote`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePolicy {
    allowed: HashSet<EndpointId>,
    bind: SocketAddr,
    relay_url: Option<RelayUrl>,
}

impl RemotePolicy {
    /// Returns the peer allowlist. Never empty.
    #[allow(dead_code)]
    pub fn allowed(&self) -> &HashSet<EndpointId> {
        &self.allowed
    }

    /// Returns the explicit socket address the endpoint binds.
    #[allow(dead_code)]
    pub fn bind_addr(&self) -> SocketAddr {
        self.bind
    }

    /// Returns the optional configured relay URL.
    #[allow(dead_code)]
    pub fn relay_url(&self) -> Option<&RelayUrl> {
        self.relay_url.as_ref()
    }
}

/// Validated configuration for [`PeerPolicy::RelayOnly`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayPolicy {
    allowed: HashSet<EndpointId>,
    relay_url: RelayUrl,
}

impl RelayPolicy {
    /// Returns the peer allowlist. Never empty.
    #[allow(dead_code)]
    pub fn allowed(&self) -> &HashSet<EndpointId> {
        &self.allowed
    }

    /// Returns the configured relay URL used for every path.
    #[allow(dead_code)]
    pub fn relay_url(&self) -> &RelayUrl {
        &self.relay_url
    }
}

/// Transport addresses reported by a bound endpoint.
///
/// Reachable direct and configured relay addresses are reported separately.
/// Relay-only policies report no direct address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportReport {
    /// The local endpoint identity.
    pub endpoint_id: EndpointId,
    /// The bound direct socket address, if this policy binds a direct transport.
    pub direct: Option<SocketAddr>,
    /// The configured relay URL, if this policy configures one.
    pub relay_url: Option<RelayUrl>,
}

impl TransportReport {
    /// Builds the dial address for clients from the reported transports.
    pub fn endpoint_addr(&self) -> EndpointAddr {
        let mut addr = EndpointAddr::new(self.endpoint_id);
        if let Some(direct) = self.direct {
            addr = addr.with_ip_addr(direct);
        }
        if let Some(relay_url) = self.relay_url.as_ref() {
            addr = addr.with_relay_url(relay_url.clone());
        }
        addr
    }
}

impl PeerPolicy {
    /// Returns the default local-only policy.
    #[allow(dead_code)]
    pub fn local_only() -> Self {
        Self::LocalOnly
    }

    /// Builds a validated remote policy from already parsed configuration.
    pub fn remote(
        allowed: impl IntoIterator<Item = EndpointId>,
        bind: SocketAddr,
        relay_url: Option<RelayUrl>,
    ) -> Result<Self> {
        let allowed: HashSet<EndpointId> = allowed.into_iter().collect();
        ensure!(
            !allowed.is_empty(),
            "remote Iroh policy requires a nonempty peer allowlist"
        );
        Ok(Self::Remote(RemotePolicy {
            allowed,
            bind,
            relay_url,
        }))
    }

    /// Builds a validated relay-only policy from already parsed configuration.
    pub fn relay_only(
        allowed: impl IntoIterator<Item = EndpointId>,
        relay_url: RelayUrl,
    ) -> Result<Self> {
        let allowed: HashSet<EndpointId> = allowed.into_iter().collect();
        ensure!(
            !allowed.is_empty(),
            "relay-only Iroh policy requires a nonempty peer allowlist"
        );
        Ok(Self::RelayOnly(RelayPolicy { allowed, relay_url }))
    }

    /// Parses policy configuration from optional mode, allowlist, bind, and relay
    /// strings.
    ///
    /// A missing or empty `mode` selects local-only mode. `local`, `local-only`,
    /// and `localonly` are accepted for local mode; `remote` requires both
    /// `allowlist` and `bind`; `relay`, `relay-only`, and `relayonly` require
    /// `allowlist` and `relay_url` and reject `bind`. Mode-specific settings
    /// supplied to another mode are rejected rather than silently ignored.
    pub fn parse(
        mode: Option<&str>,
        allowlist: Option<&str>,
        bind: Option<&str>,
        relay_url: Option<&str>,
    ) -> Result<Self> {
        let mode = mode
            .map(str::trim)
            .filter(|mode| !mode.is_empty())
            .unwrap_or("local-only");
        match mode.to_ascii_lowercase().as_str() {
            "local" | "local-only" | "localonly" => {
                ensure!(
                    is_absent(allowlist),
                    "local-only Iroh policy does not accept a peer allowlist"
                );
                ensure!(
                    is_absent(bind),
                    "local-only Iroh policy does not accept a bind address"
                );
                ensure!(
                    is_absent(relay_url),
                    "local-only Iroh policy does not accept a relay URL"
                );
                Ok(Self::LocalOnly)
            }
            "remote" => {
                let allowlist =
                    allowlist.context("remote Iroh policy requires a peer allowlist")?;
                let bind = bind.context("remote Iroh policy requires an explicit bind address")?;
                Self::parse_remote(allowlist, bind, relay_url)
            }
            "relay" | "relay-only" | "relayonly" => {
                ensure!(
                    is_absent(bind),
                    "relay-only Iroh policy does not accept a bind address"
                );
                let allowlist =
                    allowlist.context("relay-only Iroh policy requires a peer allowlist")?;
                let relay_url = relay_url.context("relay-only Iroh policy requires a relay URL")?;
                Self::parse_relay_only(allowlist, relay_url)
            }
            other => {
                bail!(
                    "unknown Iroh peer policy mode {other:?}; expected local-only, remote, or relay-only"
                )
            }
        }
    }

    /// Parses a remote policy from comma- or whitespace-separated endpoint IDs,
    /// an explicit socket bind address, and an optional relay URL.
    pub fn parse_remote(allowlist: &str, bind: &str, relay_url: Option<&str>) -> Result<Self> {
        let allowed = parse_allowlist(allowlist)?;
        let bind = bind
            .trim()
            .parse::<SocketAddr>()
            .with_context(|| format!("invalid Iroh bind address {bind:?}"))?;
        let relay_url = match relay_url {
            None => None,
            Some(value) => Some(parse_relay_url(value)?),
        };
        Self::remote(allowed, bind, relay_url)
    }

    /// Parses a relay-only policy from comma- or whitespace-separated endpoint
    /// IDs and one relay URL. No direct bind address is accepted.
    pub fn parse_relay_only(allowlist: &str, relay_url: &str) -> Result<Self> {
        let allowed = parse_allowlist(allowlist)?;
        let relay_url = parse_relay_url(relay_url)?;
        Self::relay_only(allowed, relay_url)
    }

    /// Applies this policy's identity, transport, relay, and bind configuration
    /// to an existing endpoint builder.
    #[allow(dead_code)]
    pub fn configure_builder(
        &self,
        builder: Builder,
        identity: Option<SecretKey>,
    ) -> Result<Builder> {
        let builder = match identity {
            Some(identity) => builder.secret_key(identity),
            None => builder,
        };
        match self {
            Self::LocalOnly => Ok(builder
                .clear_relay_transports()
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports()
                .bind_addr(LOCAL_BIND)?),
            Self::Remote(remote) => {
                let relay_mode = match remote.relay_url.as_ref() {
                    Some(relay_url) => RelayMode::custom([relay_url.clone()]),
                    None => RelayMode::Disabled,
                };
                Ok(builder
                    .clear_relay_transports()
                    .relay_mode(relay_mode)
                    .clear_ip_transports()
                    .bind_addr(remote.bind)?)
            }
            Self::RelayOnly(relay) => Ok(builder
                .clear_relay_transports()
                .relay_mode(RelayMode::custom([relay.relay_url.clone()]))
                .clear_ip_transports()),
        }
    }

    /// Binds an endpoint with this policy and the given supported ALPNs.
    ///
    /// When `SAKTI_BLOOD_IROH_TRUST_ROOT` names a DER-encoded test root
    /// certificate, ordinary relay certificate verification uses that root.
    pub async fn bind_endpoint(
        &self,
        identity: Option<SecretKey>,
        alpns: Vec<Vec<u8>>,
    ) -> Result<Endpoint> {
        let trust_root = configured_trust_root()?;
        self.bind_endpoint_with_ca(identity, alpns, trust_root)
            .await
    }

    /// Binds an endpoint with this policy, the given supported ALPNs, and an
    /// optional explicit TLS trust configuration for relay connections.
    pub async fn bind_endpoint_with_ca(
        &self,
        identity: Option<SecretKey>,
        alpns: Vec<Vec<u8>>,
        ca_tls_config: Option<CaTlsConfig>,
    ) -> Result<Endpoint> {
        let mut builder = self.configure_builder(Endpoint::builder(presets::Minimal), identity)?;
        if let Some(ca_tls_config) = ca_tls_config {
            builder = builder.ca_tls_config(ca_tls_config);
        }
        builder
            .alpns(alpns)
            .bind()
            .await
            .context("bind Iroh endpoint")
    }

    /// Returns the configured relay URL, if any.
    #[allow(dead_code)]
    pub fn relay_url(&self) -> Option<&RelayUrl> {
        match self {
            Self::LocalOnly => None,
            Self::Remote(remote) => remote.relay_url.as_ref(),
            Self::RelayOnly(relay) => Some(&relay.relay_url),
        }
    }

    /// Returns whether this policy disables direct IP transports.
    pub fn is_relay_only(&self) -> bool {
        matches!(self, Self::RelayOnly(_))
    }

    /// Reports reachable direct and configured relay addresses separately.
    pub fn transport_report(&self, endpoint: &Endpoint) -> Result<TransportReport> {
        let sockets = endpoint.bound_sockets();
        let direct = match self {
            Self::LocalOnly => Some(
                sockets
                    .iter()
                    .copied()
                    .find(|socket| socket.ip().is_loopback())
                    .context("Iroh did not bind a loopback socket")?,
            ),
            Self::Remote(remote) => {
                let matching = (!remote.bind.ip().is_unspecified())
                    .then(|| {
                        sockets
                            .iter()
                            .copied()
                            .find(|socket| socket.ip() == remote.bind.ip())
                    })
                    .flatten();
                Some(
                    matching
                        .or_else(|| sockets.first().copied())
                        .context("Iroh did not bind a socket")?,
                )
            }
            Self::RelayOnly(_) => {
                ensure!(
                    sockets.is_empty(),
                    "relay-only Iroh endpoint unexpectedly bound a direct socket"
                );
                None
            }
        };
        let relay_url = match self {
            Self::LocalOnly => None,
            Self::Remote(remote) => remote.relay_url.clone(),
            Self::RelayOnly(relay) => Some(relay.relay_url.clone()),
        };
        Ok(TransportReport {
            endpoint_id: endpoint.id(),
            direct,
            relay_url,
        })
    }

    /// Returns whether an authenticated remote endpoint ID is admitted.
    #[allow(dead_code)]
    pub fn admits(&self, remote: EndpointId) -> bool {
        match self {
            Self::LocalOnly => true,
            Self::Remote(remote_policy) => remote_policy.allowed.contains(&remote),
            Self::RelayOnly(relay) => relay.allowed.contains(&remote),
        }
    }

    /// Admits a completed Iroh connection using its authenticated endpoint ID.
    ///
    /// Call this after the handshake completes and before accepting streams or
    /// reading application traffic, independent of the negotiated ALPN.
    pub fn admit_connection(&self, connection: &Connection) -> Result<()> {
        let remote = connection.remote_id();
        ensure!(
            self.admits(remote),
            "Iroh peer {remote} is not in the configured allowlist"
        );
        Ok(())
    }
}

fn is_absent(value: Option<&str>) -> bool {
    value.is_none_or(|value| value.trim().is_empty())
}

fn parse_allowlist(value: &str) -> Result<HashSet<EndpointId>> {
    let mut allowed = HashSet::new();
    for token in value.split(|character: char| character == ',' || character.is_whitespace()) {
        if token.is_empty() {
            continue;
        }
        let endpoint_id = token
            .parse::<EndpointId>()
            .with_context(|| format!("invalid Iroh EndpointId {token:?}"))?;
        allowed.insert(endpoint_id);
    }
    ensure!(
        !allowed.is_empty(),
        "Iroh policy requires a nonempty peer allowlist"
    );
    Ok(allowed)
}

fn parse_relay_url(value: &str) -> Result<RelayUrl> {
    let value = value.trim();
    ensure!(
        !value.is_empty(),
        "configured Iroh relay URL must not be empty"
    );
    value
        .parse::<RelayUrl>()
        .with_context(|| format!("invalid Iroh relay URL {value:?}"))
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use super::*;
    use iroh::endpoint::VarInt;

    const REQUEST_ALPN: &[u8] = b"sakti/health/1";
    const SUBSCRIPTION_ALPN: &[u8] = b"sakti/conversation-fixture/1";

    fn peer_id(seed: u8) -> EndpointId {
        SecretKey::from_bytes(&[seed; 32]).public()
    }

    #[derive(Clone, Copy, Debug)]
    enum ExpectedPath {
        Direct,
        Relay,
    }

    async fn bind_test_endpoint(
        policy: &PeerPolicy,
        identity: Option<SecretKey>,
        alpns: Vec<Vec<u8>>,
    ) -> Result<Endpoint> {
        let builder = policy.configure_builder(Endpoint::builder(presets::Minimal), identity)?;
        builder
            .alpns(alpns)
            .bind()
            .await
            .context("bind test Iroh endpoint")
    }

    async fn wait_online(endpoint: &Endpoint) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(10), endpoint.online())
            .await
            .context("Iroh endpoint did not reach its relay")?;
        Ok(())
    }

    async fn wait_for_path(connection: &Connection, expected: ExpectedPath) -> Result<()> {
        let wait = async {
            loop {
                let paths = connection.paths();
                if !paths.is_empty() {
                    match expected {
                        ExpectedPath::Direct => {
                            ensure!(
                                paths.iter().all(|path| path.is_ip()),
                                "unexpected relay path on direct connection"
                            );
                            if paths.iter().any(|path| path.is_selected() && path.is_ip()) {
                                return Ok::<(), anyhow::Error>(());
                            }
                        }
                        ExpectedPath::Relay => {
                            ensure!(
                                paths.iter().all(|path| path.is_relay()),
                                "unexpected direct path on relay-only connection"
                            );
                            if paths
                                .iter()
                                .any(|path| path.is_selected() && path.is_relay())
                            {
                                return Ok::<(), anyhow::Error>(());
                            }
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .context("timed out waiting for selected Iroh path")?
    }

    async fn connect_once(
        endpoint: &Endpoint,
        address: EndpointAddr,
        alpn: &[u8],
        expected: ExpectedPath,
    ) -> Result<()> {
        let connection =
            tokio::time::timeout(Duration::from_secs(10), endpoint.connect(address, alpn))
                .await
                .context("connect timed out")??;
        ensure!(
            connection.alpn() == alpn,
            "unexpected negotiated ALPN {:?}",
            connection.alpn()
        );
        wait_for_path(&connection, expected).await?;
        // Wait for the server to close the original connection before the
        // caller reconnects.
        tokio::time::timeout(Duration::from_secs(10), connection.closed())
            .await
            .context("timed out waiting for server close")?;
        Ok(())
    }

    async fn accept_checked(
        policy: &PeerPolicy,
        endpoint: &Endpoint,
        alpn: &[u8],
        expected_path: Option<ExpectedPath>,
    ) -> Result<bool> {
        let incoming = tokio::time::timeout(Duration::from_secs(10), endpoint.accept())
            .await
            .context("accept timed out")?
            .context("listener closed")?;
        let connection = tokio::time::timeout(Duration::from_secs(10), incoming)
            .await
            .context("handshake timed out")??;
        ensure!(
            connection.alpn() == alpn,
            "unexpected negotiated ALPN {:?}",
            connection.alpn()
        );
        let admitted = policy.admit_connection(&connection).is_ok();
        if admitted {
            if let Some(expected) = expected_path {
                wait_for_path(&connection, expected).await?;
            }
            connection.close(VarInt::from(0u32), b"test complete");
        } else {
            connection.close(VarInt::from(1u32), b"peer not admitted");
        }
        Ok(admitted)
    }

    async fn connect_denied(endpoint: &Endpoint, address: EndpointAddr, alpn: &[u8]) -> Result<()> {
        let connection =
            tokio::time::timeout(Duration::from_secs(10), endpoint.connect(address, alpn))
                .await
                .context("connect timed out")??;
        tokio::time::timeout(Duration::from_secs(10), connection.closed())
            .await
            .context("timed out waiting for denied connection to close")?;
        Ok(())
    }

    #[test]
    fn default_policy_is_local_only() {
        assert_eq!(PeerPolicy::default(), PeerPolicy::LocalOnly);
        assert_eq!(PeerPolicy::local_only(), PeerPolicy::LocalOnly);
        assert_eq!(
            PeerPolicy::parse(None, None, None, None).unwrap(),
            PeerPolicy::LocalOnly
        );
        assert_eq!(
            PeerPolicy::parse(Some("local-only"), None, None, None).unwrap(),
            PeerPolicy::LocalOnly
        );
    }

    #[test]
    fn rejects_invalid_or_incomplete_remote_configuration() {
        let peer = peer_id(7);
        let bind = "127.0.0.1:0";
        let relay = "https://127.0.0.1:4001/";

        assert!(PeerPolicy::parse(Some("remote"), None, Some(bind), None).is_err());
        assert!(PeerPolicy::parse(Some("remote"), Some("  "), Some(bind), None).is_err());
        assert!(PeerPolicy::parse(Some("remote"), Some("not-a-peer"), Some(bind), None).is_err());
        assert!(PeerPolicy::parse(Some("remote"), Some(&peer.to_string()), None, None).is_err());
        assert!(
            PeerPolicy::parse(Some("remote"), Some(&peer.to_string()), Some(""), None).is_err()
        );
        assert!(
            PeerPolicy::parse(
                Some("remote"),
                Some(&peer.to_string()),
                Some("not-an-address"),
                None
            )
            .is_err()
        );
        assert!(
            PeerPolicy::parse(
                Some("remote"),
                Some(&peer.to_string()),
                Some(bind),
                Some("not-a-relay-url")
            )
            .is_err()
        );
        assert!(
            PeerPolicy::parse(
                Some("remote"),
                Some(&peer.to_string()),
                Some(bind),
                Some("   ")
            )
            .is_err()
        );
        assert!(PeerPolicy::parse(Some("elsewhere"), None, None, None).is_err());
        assert!(
            PeerPolicy::parse(
                Some("local-only"),
                Some(&peer.to_string()),
                Some(bind),
                None
            )
            .is_err()
        );
        assert!(PeerPolicy::parse(Some("local-only"), None, Some(bind), None).is_err());
        assert!(PeerPolicy::parse(Some("local-only"), None, None, Some(relay)).is_err());
        assert!(PeerPolicy::remote([], "127.0.0.1:0".parse().unwrap(), None).is_err());

        assert!(PeerPolicy::parse(Some("relay-only"), None, None, Some(relay)).is_err());
        assert!(
            PeerPolicy::parse(Some("relay-only"), Some(&peer.to_string()), None, None).is_err()
        );
        assert!(
            PeerPolicy::parse(
                Some("relay-only"),
                Some(&peer.to_string()),
                Some(bind),
                Some(relay)
            )
            .is_err()
        );
        assert!(
            PeerPolicy::parse(
                Some("relay-only"),
                Some(&peer.to_string()),
                None,
                Some("not-a-relay-url")
            )
            .is_err()
        );
        assert!(PeerPolicy::relay_only([], relay.parse().unwrap()).is_err());
    }

    #[test]
    fn parses_remote_allowlist_bind_and_optional_relay() {
        let first = peer_id(1);
        let second = peer_id(2);
        let allowlist = format!("{}, {}", first, second);
        let policy = PeerPolicy::parse(
            Some("remote"),
            Some(&allowlist),
            Some("127.0.0.1:4000"),
            Some("https://127.0.0.1:4001/"),
        )
        .unwrap();
        let PeerPolicy::Remote(remote) = &policy else {
            panic!("expected remote policy");
        };
        assert_eq!(remote.allowed().len(), 2);
        assert!(remote.allowed().contains(&first));
        assert!(remote.allowed().contains(&second));
        assert_eq!(remote.bind_addr(), "127.0.0.1:4000".parse().unwrap());
        assert_eq!(
            remote.relay_url().unwrap().as_str(),
            "https://127.0.0.1:4001/"
        );
        let configured_relay = remote.relay_url().cloned();
        assert!(policy.admits(first));
        assert!(policy.admits(second));
        assert!(!policy.admits(peer_id(3)));

        let direct = PeerPolicy::parse_remote(&first.to_string(), "127.0.0.1:0", None).unwrap();
        let PeerPolicy::Remote(remote) = &direct else {
            panic!("expected remote policy");
        };
        assert!(remote.relay_url().is_none());

        let report = TransportReport {
            endpoint_id: first,
            direct: Some("127.0.0.1:5000".parse().unwrap()),
            relay_url: configured_relay,
        };
        let addr = report.endpoint_addr();
        assert_eq!(
            addr.ip_addrs().next().copied(),
            Some("127.0.0.1:5000".parse().unwrap())
        );
        assert_eq!(addr.relay_urls().next(), report.relay_url.as_ref());
    }

    #[test]
    fn parses_relay_only_allowlist_and_relay() {
        let first = peer_id(1);
        let second = peer_id(2);
        let allowlist = format!("{}, {}", first, second);
        let policy = PeerPolicy::parse(
            Some("relay"),
            Some(&allowlist),
            None,
            Some("https://127.0.0.1:4001/"),
        )
        .unwrap();
        assert!(policy.is_relay_only());
        let PeerPolicy::RelayOnly(relay) = &policy else {
            panic!("expected relay-only policy");
        };
        assert_eq!(relay.allowed().len(), 2);
        assert_eq!(relay.relay_url().as_str(), "https://127.0.0.1:4001/");
        assert_eq!(policy.relay_url(), Some(relay.relay_url()));
        assert!(policy.admits(first));
        assert!(policy.admits(second));
        assert!(!policy.admits(peer_id(3)));

        let report = TransportReport {
            endpoint_id: first,
            direct: None,
            relay_url: Some("https://127.0.0.1:4001/".parse().unwrap()),
        };
        let addr = report.endpoint_addr();
        assert_eq!(addr.ip_addrs().count(), 0);
        assert_eq!(addr.relay_urls().next(), report.relay_url.as_ref());
    }

    #[tokio::test]
    async fn local_only_preserves_loopback_binding_and_admission() {
        let policy = PeerPolicy::default();
        let endpoint = policy
            .bind_endpoint(
                None,
                vec![REQUEST_ALPN.to_vec(), SUBSCRIPTION_ALPN.to_vec()],
            )
            .await
            .unwrap();
        let report = policy.transport_report(&endpoint).unwrap();
        let direct = report.direct.unwrap();
        assert!(direct.ip().is_loopback());
        assert!(report.relay_url.is_none());
        let addr = report.endpoint_addr();
        assert_eq!(addr.ip_addrs().count(), 1);
        assert_eq!(addr.relay_urls().count(), 0);
        assert!(policy.admits(endpoint.id()));
        endpoint.close().await;
    }

    #[tokio::test]
    async fn direct_admission_checks_authenticated_peer_path_and_reconnect_on_both_alpns() {
        let allowed_client = PeerPolicy::default()
            .bind_endpoint(None, vec![])
            .await
            .unwrap();
        let unknown_client = PeerPolicy::default()
            .bind_endpoint(None, vec![])
            .await
            .unwrap();
        let server_policy =
            PeerPolicy::remote([allowed_client.id()], "127.0.0.1:0".parse().unwrap(), None)
                .unwrap();
        let server = server_policy
            .bind_endpoint(
                None,
                vec![REQUEST_ALPN.to_vec(), SUBSCRIPTION_ALPN.to_vec()],
            )
            .await
            .unwrap();
        let report = server_policy.transport_report(&server).unwrap();
        let direct = report.direct.unwrap();
        assert!(direct.ip().is_loopback());
        assert_eq!(report.relay_url, None);
        let address = report.endpoint_addr();
        assert_eq!(address.ip_addrs().count(), 1);
        assert_eq!(address.relay_urls().count(), 0);

        for alpn in [REQUEST_ALPN, SUBSCRIPTION_ALPN] {
            for attempt in 0..2 {
                let allowed_accept =
                    accept_checked(&server_policy, &server, alpn, Some(ExpectedPath::Direct));
                let allowed_connect =
                    connect_once(&allowed_client, address.clone(), alpn, ExpectedPath::Direct);
                let (admitted, ()) = tokio::try_join!(allowed_accept, allowed_connect).unwrap();
                assert!(
                    admitted,
                    "allowed peer rejected on ALPN {alpn:?} attempt {attempt}"
                );
            }

            let unknown_accept = accept_checked(&server_policy, &server, alpn, None);
            let unknown_connect = connect_denied(&unknown_client, address.clone(), alpn);
            let (admitted, ()) = tokio::try_join!(unknown_accept, unknown_connect).unwrap();
            assert!(!admitted, "unlisted peer admitted on ALPN {alpn:?}");
        }

        server.close().await;
        allowed_client.close().await;
        unknown_client.close().await;
    }

    #[tokio::test]
    async fn relay_only_admission_checks_authenticated_peer_path_and_reconnect_on_both_alpns() {
        let relay = relay_fixture::TestRelay::start().await.unwrap();
        let relay_url = relay.url().clone();
        let allowed_secret = SecretKey::from_bytes(&[21u8; 32]);
        let unknown_secret = SecretKey::from_bytes(&[22u8; 32]);
        let server_policy =
            PeerPolicy::relay_only([allowed_secret.public()], relay_url.clone()).unwrap();
        let server = bind_test_endpoint(
            &server_policy,
            None,
            vec![REQUEST_ALPN.to_vec(), SUBSCRIPTION_ALPN.to_vec()],
        )
        .await
        .unwrap();
        wait_online(&server).await.unwrap();
        let report = server_policy.transport_report(&server).unwrap();
        assert!(report.direct.is_none());
        assert_eq!(report.relay_url.as_ref(), Some(&relay_url));
        let address = report.endpoint_addr();
        assert_eq!(address.ip_addrs().count(), 0);
        assert_eq!(address.relay_urls().count(), 1);
        assert_eq!(address.relay_urls().next(), Some(&relay_url));

        let allowed_policy = PeerPolicy::relay_only([server.id()], relay_url.clone()).unwrap();
        let unknown_policy = PeerPolicy::relay_only([server.id()], relay_url.clone()).unwrap();

        for alpn in [REQUEST_ALPN, SUBSCRIPTION_ALPN] {
            for attempt in 0..2 {
                let allowed_client =
                    bind_test_endpoint(&allowed_policy, Some(allowed_secret.clone()), vec![])
                        .await
                        .unwrap();
                wait_online(&allowed_client).await.unwrap();
                let allowed_accept =
                    accept_checked(&server_policy, &server, alpn, Some(ExpectedPath::Relay));
                let allowed_connect =
                    connect_once(&allowed_client, address.clone(), alpn, ExpectedPath::Relay);
                let (admitted, ()) = tokio::try_join!(allowed_accept, allowed_connect).unwrap();
                assert!(
                    admitted,
                    "allowed relay peer rejected on ALPN {alpn:?} attempt {attempt}"
                );
                allowed_client.close().await;
            }

            let unknown_client =
                bind_test_endpoint(&unknown_policy, Some(unknown_secret.clone()), vec![])
                    .await
                    .unwrap();
            wait_online(&unknown_client).await.unwrap();
            let unknown_accept = accept_checked(&server_policy, &server, alpn, None);
            let unknown_connect = connect_denied(&unknown_client, address.clone(), alpn);
            let (admitted, ()) = tokio::try_join!(unknown_accept, unknown_connect).unwrap();
            assert!(!admitted, "unlisted relay peer admitted on ALPN {alpn:?}");
            unknown_client.close().await;
        }

        server.close().await;
        relay.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn https_relay_only_verifies_test_root_admission_and_reconnect_on_both_alpns() {
        let relay = relay_fixture::TestRelay::start_tls().await.unwrap();
        assert!(relay.url().as_str().starts_with("https://"));
        let trust_root = relay
            .trust_root_der()
            .expect("TLS relay exposes a test trust root")
            .to_vec();
        let ca = trust_root_from_der(trust_root);
        let relay_url = relay.url().clone();
        let allowed_secret = SecretKey::from_bytes(&[41u8; 32]);
        let unknown_secret = SecretKey::from_bytes(&[42u8; 32]);
        let server_policy =
            PeerPolicy::relay_only([allowed_secret.public()], relay_url.clone()).unwrap();
        let server = server_policy
            .bind_endpoint_with_ca(
                None,
                vec![REQUEST_ALPN.to_vec(), SUBSCRIPTION_ALPN.to_vec()],
                Some(ca.clone()),
            )
            .await
            .unwrap();
        wait_online(&server).await.unwrap();
        let report = server_policy.transport_report(&server).unwrap();
        assert!(report.direct.is_none());
        assert_eq!(report.relay_url.as_ref(), Some(&relay_url));
        let address = report.endpoint_addr();
        assert_eq!(address.ip_addrs().count(), 0);
        assert_eq!(address.relay_urls().next(), Some(&relay_url));

        let allowed_policy = PeerPolicy::relay_only([server.id()], relay_url.clone()).unwrap();
        let unknown_policy = PeerPolicy::relay_only([server.id()], relay_url.clone()).unwrap();
        for alpn in [REQUEST_ALPN, SUBSCRIPTION_ALPN] {
            for attempt in 0..2 {
                let allowed_client = allowed_policy
                    .bind_endpoint_with_ca(Some(allowed_secret.clone()), vec![], Some(ca.clone()))
                    .await
                    .unwrap();
                wait_online(&allowed_client).await.unwrap();
                let allowed_accept =
                    accept_checked(&server_policy, &server, alpn, Some(ExpectedPath::Relay));
                let allowed_connect =
                    connect_once(&allowed_client, address.clone(), alpn, ExpectedPath::Relay);
                let (admitted, ()) = tokio::try_join!(allowed_accept, allowed_connect).unwrap();
                assert!(
                    admitted,
                    "allowed HTTPS relay peer rejected on ALPN {alpn:?} attempt {attempt}"
                );
                allowed_client.close().await;
            }

            let unknown_client = unknown_policy
                .bind_endpoint_with_ca(Some(unknown_secret.clone()), vec![], Some(ca.clone()))
                .await
                .unwrap();
            wait_online(&unknown_client).await.unwrap();
            let unknown_accept = accept_checked(&server_policy, &server, alpn, None);
            let unknown_connect = connect_denied(&unknown_client, address.clone(), alpn);
            let (admitted, ()) = tokio::try_join!(unknown_accept, unknown_connect).unwrap();
            assert!(
                !admitted,
                "unlisted HTTPS relay peer admitted on ALPN {alpn:?}"
            );
            unknown_client.close().await;
        }

        // Without the test trust root, ordinary verification rejects the
        // self-issued relay certificate instead of skipping validation.
        let untrusted_policy = PeerPolicy::relay_only([server.id()], relay_url).unwrap();
        let untrusted = untrusted_policy
            .bind_endpoint_with_ca(Some(SecretKey::from_bytes(&[43u8; 32])), vec![], None)
            .await
            .unwrap();
        let online = tokio::time::timeout(Duration::from_millis(1200), untrusted.online()).await;
        assert!(
            online.is_err(),
            "HTTPS relay accepted without a trusted root"
        );
        untrusted.close().await;
        server.close().await;
        relay.shutdown().await.unwrap();
    }

    fn subscription_frame(seq: u64) -> String {
        format!(
            "{{\"seq\":{seq},\"scope\":\"plan\",\"id\":\"captain\",\"turn_id\":\"fixture\",\"ts_ms\":{seq},\"event\":{{\"type\":\"text_delta\",\"delta\":\"{seq}\"}}}}"
        )
    }

    fn parse_after_seq(request: &[u8]) -> u64 {
        let text = std::str::from_utf8(request).unwrap();
        let marker = "\"after_seq\":";
        let start = text.find(marker).unwrap() + marker.len();
        text[start..]
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap()
    }

    fn cursor_poll(
        frames: Arc<Mutex<Vec<String>>>,
    ) -> impl FnMut(&[u8], &mut [u64; 2], &mut [u8]) -> Result<i32> {
        move |request, state, output| {
            if state[0] == 0 {
                state[0] = 1;
                state[1] = parse_after_seq(request);
            }
            let frames = frames.lock().unwrap();
            let cursor = state[1] as usize;
            if cursor >= frames.len() {
                return Ok(0);
            }
            let bytes = frames[cursor].as_bytes();
            output[..bytes.len()].copy_from_slice(bytes);
            state[1] += 1;
            Ok(bytes.len() as i32)
        }
    }

    async fn read_line(recv: &mut iroh::endpoint::RecvStream, buffer: &mut Vec<u8>) -> String {
        loop {
            if let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = buffer.drain(..=position).collect();
                return String::from_utf8(line)
                    .unwrap()
                    .trim_end_matches('\n')
                    .to_owned();
            }
            let chunk = tokio::time::timeout(Duration::from_secs(5), recv.read_chunk(64 * 1024))
                .await
                .expect("subscription frame timed out")
                .expect("subscription read failed")
                .expect("subscription ended before delivering a frame");
            buffer.extend_from_slice(&chunk);
        }
    }

    async fn open_subscription(
        connection: &Connection,
        after_seq: u64,
    ) -> (iroh::endpoint::RecvStream, Vec<u8>) {
        let (mut send, recv) = connection.open_bi().await.unwrap();
        let request = format!(
            "{{\"type\":\"subscribe\",\"scope\":\"plan\",\"id\":\"captain\",\"after_seq\":{after_seq}}}"
        );
        send.write_all(request.as_bytes()).await.unwrap();
        send.finish().unwrap();
        (recv, Vec::new())
    }

    #[tokio::test]
    async fn https_relay_reconnect_resumes_from_last_applied_cursor() {
        let relay = relay_fixture::TestRelay::start_tls().await.unwrap();
        let ca = trust_root_from_der(relay.trust_root_der().unwrap().to_vec());
        let relay_url = relay.url().clone();
        let allowed_secret = SecretKey::from_bytes(&[51u8; 32]);
        let server_policy =
            PeerPolicy::relay_only([allowed_secret.public()], relay_url.clone()).unwrap();
        let server = server_policy
            .bind_endpoint_with_ca(None, vec![SUBSCRIPTION_ALPN.to_vec()], Some(ca.clone()))
            .await
            .unwrap();
        wait_online(&server).await.unwrap();
        let address = server_policy
            .transport_report(&server)
            .unwrap()
            .endpoint_addr();
        let server_id = server.id();
        let frames = Arc::new(Mutex::new(vec![
            subscription_frame(1),
            subscription_frame(2),
        ]));
        let server_task = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            for _ in 0..2 {
                let incoming = tokio::time::timeout(Duration::from_secs(10), server.accept())
                    .await
                    .expect("accept timed out")
                    .expect("listener closed");
                let connection = incoming.await.unwrap();
                assert_eq!(connection.alpn(), SUBSCRIPTION_ALPN);
                wait_for_path(&connection, ExpectedPath::Relay)
                    .await
                    .unwrap();
                let frames = Arc::clone(&frames);
                tasks.spawn(async move {
                    let outcome = crate::subscription::serve_subscription(
                        &connection,
                        cursor_poll(frames),
                        crate::subscription::SubscriptionConfig {
                            poll_interval: Duration::from_millis(5),
                            write_deadline: Duration::from_millis(500),
                            max_request: 4096,
                            max_frame: crate::subscription::MAX_FRAME,
                        },
                        std::future::pending::<()>(),
                    )
                    .await;
                    connection.close(VarInt::from(0u32), b"cursor test complete");
                    outcome
                });
            }
            while let Some(joined) = tasks.join_next().await {
                joined.unwrap().unwrap();
            }
            server.close().await;
        });

        let client_policy = PeerPolicy::relay_only([server_id], relay_url).unwrap();
        let client = client_policy
            .bind_endpoint_with_ca(Some(allowed_secret), vec![], Some(ca))
            .await
            .unwrap();
        wait_online(&client).await.unwrap();

        let first = tokio::time::timeout(
            Duration::from_secs(10),
            client.connect(address.clone(), SUBSCRIPTION_ALPN),
        )
        .await
        .unwrap()
        .unwrap();
        wait_for_path(&first, ExpectedPath::Relay).await.unwrap();
        let (mut recv, mut buffer) = open_subscription(&first, 0).await;
        let applied = read_line(&mut recv, &mut buffer).await;
        assert_eq!(applied, subscription_frame(1));
        first.close(VarInt::from(0u32), b"applied seq 1");
        let _ = first.closed().await;

        let resumed = tokio::time::timeout(
            Duration::from_secs(10),
            client.connect(address, SUBSCRIPTION_ALPN),
        )
        .await
        .unwrap()
        .unwrap();
        wait_for_path(&resumed, ExpectedPath::Relay).await.unwrap();
        let (mut recv, mut buffer) = open_subscription(&resumed, 1).await;
        assert_eq!(
            read_line(&mut recv, &mut buffer).await,
            subscription_frame(2)
        );
        resumed.close(VarInt::from(0u32), b"resumed complete");
        let _ = resumed.closed().await;
        tokio::time::timeout(Duration::from_secs(10), server_task)
            .await
            .unwrap()
            .unwrap();
        client.close().await;
        relay.shutdown().await.unwrap();
    }

    #[test]
    fn local_only_admission_has_no_allowlist() {
        let policy = PeerPolicy::default();
        assert!(policy.admits(peer_id(9)));
    }
}
