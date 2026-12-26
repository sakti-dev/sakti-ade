//! Iroh peer admission and endpoint binding policy.
//!
//! [`PeerPolicy::LocalOnly`] preserves the historical loopback-only endpoint:
//! relays are disabled, the endpoint binds `127.0.0.1:0`, and no peer allowlist
//! is consulted. [`PeerPolicy::Remote`] requires an explicit socket bind address
//! and a nonempty allowlist of Iroh [`EndpointId`]s, optionally with one custom
//! relay URL. Admission checks the authenticated endpoint ID from the completed
//! Iroh handshake before the caller reads application traffic, on every ALPN.

use std::{
    collections::HashSet,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
};

use anyhow::{Context, Result, bail, ensure};
#[cfg(test)]
use iroh::EndpointAddr;
use iroh::{
    Endpoint, EndpointId, RelayMode, RelayUrl, SecretKey,
    endpoint::{Builder, Connection, presets},
};

const LOCAL_BIND: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));

/// Policy selecting local-only or explicitly configured remote Iroh access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerPolicy {
    /// The historical loopback-only endpoint with relays disabled.
    LocalOnly,
    /// A remotely reachable endpoint restricted to an explicit peer allowlist.
    Remote(RemotePolicy),
}

impl Default for PeerPolicy {
    fn default() -> Self {
        Self::LocalOnly
    }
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

/// Address information reported by a bound endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressReport {
    /// The local endpoint identity.
    pub endpoint_id: EndpointId,
    /// The bound direct socket address.
    pub socket: SocketAddr,
    /// The configured relay URL, if this policy configures one.
    pub relay_url: Option<RelayUrl>,
}

#[cfg(test)]
impl AddressReport {
    /// Builds the dial address advertised to clients.
    pub fn endpoint_addr(&self) -> EndpointAddr {
        let mut addr = EndpointAddr::new(self.endpoint_id).with_ip_addr(self.socket);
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

    /// Parses policy configuration from optional mode, allowlist, bind, and relay
    /// strings.
    ///
    /// A missing or empty `mode` selects local-only mode. `local`, `local-only`,
    /// and `localonly` are accepted for local mode; `remote` requires both
    /// `allowlist` and `bind`. Remote-only settings supplied to local mode are
    /// rejected rather than silently ignored.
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
            other => {
                bail!("unknown Iroh peer policy mode {other:?}; expected local-only or remote")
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
        }
    }

    /// Binds an endpoint with this policy and the given supported ALPNs.
    pub async fn bind_endpoint(
        &self,
        identity: Option<SecretKey>,
        alpns: Vec<Vec<u8>>,
    ) -> Result<Endpoint> {
        let builder = self.configure_builder(Endpoint::builder(presets::Minimal), identity)?;
        builder
            .alpns(alpns)
            .bind()
            .await
            .context("bind Iroh endpoint")
    }

    /// Reports the local endpoint address after binding.
    pub fn address_report(&self, endpoint: &Endpoint) -> Result<AddressReport> {
        let sockets = endpoint.bound_sockets();
        let socket = match self {
            Self::LocalOnly => sockets
                .iter()
                .copied()
                .find(|socket| socket.ip().is_loopback())
                .context("Iroh did not bind a loopback socket")?,
            Self::Remote(remote) => {
                let matching = (!remote.bind.ip().is_unspecified())
                    .then(|| {
                        sockets
                            .iter()
                            .copied()
                            .find(|socket| socket.ip() == remote.bind.ip())
                    })
                    .flatten();
                matching
                    .or_else(|| sockets.first().copied())
                    .context("Iroh did not bind a socket")?
            }
        };
        let relay_url = match self {
            Self::LocalOnly => None,
            Self::Remote(remote) => remote.relay_url.clone(),
        };
        Ok(AddressReport {
            endpoint_id: endpoint.id(),
            socket,
            relay_url,
        })
    }

    /// Returns whether an authenticated remote endpoint ID is admitted.
    #[allow(dead_code)]
    pub fn admits(&self, remote: EndpointId) -> bool {
        match self {
            Self::LocalOnly => true,
            Self::Remote(remote_policy) => remote_policy.allowed.contains(&remote),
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
        "remote Iroh policy requires a nonempty peer allowlist"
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
    use super::*;
    use iroh::endpoint::VarInt;

    const REQUEST_ALPN: &[u8] = b"sakti/health/1";
    const SUBSCRIPTION_ALPN: &[u8] = b"sakti/conversation-fixture/1";

    fn peer_id(seed: u8) -> EndpointId {
        SecretKey::from_bytes(&[seed; 32]).public()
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
        assert!(
            PeerPolicy::parse(
                Some("local-only"),
                None,
                None,
                Some("https://relay.example.invalid")
            )
            .is_err()
        );
        assert!(PeerPolicy::remote([], "127.0.0.1:0".parse().unwrap(), None).is_err());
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

        let report = AddressReport {
            endpoint_id: first,
            socket: "127.0.0.1:5000".parse().unwrap(),
            relay_url: configured_relay,
        };
        let addr = report.endpoint_addr();
        assert_eq!(
            addr.ip_addrs().next().copied(),
            Some("127.0.0.1:5000".parse().unwrap())
        );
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
        let report = policy.address_report(&endpoint).unwrap();
        assert!(report.socket.ip().is_loopback());
        assert!(report.relay_url.is_none());
        let addr = report.endpoint_addr();
        assert_eq!(addr.ip_addrs().count(), 1);
        assert_eq!(addr.relay_urls().count(), 0);
        assert!(policy.admits(endpoint.id()));
        endpoint.close().await;
    }

    async fn accept_checked(policy: &PeerPolicy, endpoint: &Endpoint, alpn: &[u8]) -> Result<bool> {
        let incoming = tokio::time::timeout(std::time::Duration::from_secs(5), endpoint.accept())
            .await
            .context("accept timed out")?
            .context("listener closed")?;
        let connection = tokio::time::timeout(std::time::Duration::from_secs(5), incoming)
            .await
            .context("handshake timed out")??;
        ensure!(
            connection.alpn() == alpn,
            "unexpected negotiated ALPN {:?}",
            connection.alpn()
        );
        let admitted = policy.admit_connection(&connection).is_ok();
        connection.close(VarInt::from(0u32), b"test complete");
        Ok(admitted)
    }

    #[tokio::test]
    async fn remote_admission_checks_authenticated_peer_on_both_alpns() {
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
        let report = server_policy.address_report(&server).unwrap();
        assert!(report.socket.ip().is_loopback());
        assert_eq!(report.relay_url, None);
        let address = report.endpoint_addr();

        for alpn in [REQUEST_ALPN, SUBSCRIPTION_ALPN] {
            let allowed_accept = accept_checked(&server_policy, &server, alpn);
            let allowed_connect = async {
                let connection = allowed_client.connect(address.clone(), alpn).await?;
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                connection.close(VarInt::from(0u32), b"allowed client done");
                Ok::<(), anyhow::Error>(())
            };
            let (admitted, _) = tokio::try_join!(allowed_accept, allowed_connect).unwrap();
            assert!(admitted, "allowed peer rejected on ALPN {alpn:?}");

            let unknown_accept = accept_checked(&server_policy, &server, alpn);
            let unknown_connect = async {
                let connection = unknown_client.connect(address.clone(), alpn).await?;
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                connection.close(VarInt::from(0u32), b"unknown client done");
                Ok::<(), anyhow::Error>(())
            };
            let (admitted, _) = tokio::try_join!(unknown_accept, unknown_connect).unwrap();
            assert!(!admitted, "unlisted peer admitted on ALPN {alpn:?}");
        }

        server.close().await;
        allowed_client.close().await;
        unknown_client.close().await;
    }

    #[test]
    fn local_only_admission_has_no_allowlist() {
        let policy = PeerPolicy::default();
        assert!(policy.admits(peer_id(9)));
    }
}
