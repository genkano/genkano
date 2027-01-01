//! Le réseau des extensions : l'hôte fait les demandes à leur place, vers les
//! seules adresses acceptées.

use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Client, Method, Url, redirect};
use rustls::crypto::CryptoProvider;
use rustls::{ClientConfig, RootCertStore};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::LinkedAccount;
use crate::runtime::bindings::genkano::extension::{network, types};

pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);
/// Une extension du magasin fait quelques centaines de kilooctets, parfois sur un réseau lent.
const DOWNLOAD: Duration = Duration::from_secs(60);
/// Devant un nom, tous ses sous-domaines.
const ANY: char = '*';
const SOCKET: &str = "tls://";
const MAX_HOPS: usize = 3;
const MAX_URL: usize = 4 * 1024;
const MAX_HEADERS: usize = 30;
const MAX_BODY: usize = 64 * 1024;
pub(crate) const MAX_RESPONSE: usize = 1024 * 1024;
/// L'hôte règle lui-même la connexion : ces en-têtes pourraient viser un autre
/// service derrière la même adresse, ou couper la demande en deux.
const RESERVED: [&str; 9] =
    ["host", "connection", "content-length", "expect", "keep-alive", "te", "trailer", "transfer-encoding", "upgrade"];

/// Une adresse n'est pas acceptable dans une fiche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum InvalidAddress {
    /// Ce n'est pas un serveur web.
    #[error(
        "une adresse s'écrit « https://nom », « https://nom:port » ou « tls://nom:port », sans chemin ; « *. » devant un domaine complet désigne ses sous-domaines"
    )]
    Form,
    /// Les demandes passeraient en clair sur Internet.
    #[error("une adresse d'Internet commence par https ; http est réservé au réseau de la maison")]
    Plain,
}

/// Un serveur qu'une extension peut joindre : protocole, nom et port. Une étoile devant
/// le nom désigne tous les sous-domaines.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address(String);

impl Address {
    /// Le serveur d'une adresse complète.
    fn of(url: &Url) -> Option<Self> {
        matches!(url.scheme(), "http" | "https").then(|| Self(url.origin().ascii_serialization()))
    }

    /// Le serveur qui parle autre chose que HTTP, toujours chiffré.
    pub(crate) fn socket(host: &str, port: u16) -> Option<Self> {
        format!("{SOCKET}{host}:{port}").try_into().ok().filter(Self::is_one)
    }

    /// Un seul serveur web, et non un domaine ou un autre protocole.
    pub(crate) fn is_one_site(&self) -> bool {
        self.is_one() && !self.0.starts_with(SOCKET)
    }

    fn is_one(&self) -> bool {
        !self.0.contains(ANY)
    }

    /// L'accord donné à cette adresse vaut pour l'autre, qui n'a jamais d'étoile.
    pub(crate) fn permits(&self, asked: &Self) -> bool {
        let Some((scheme, domain)) = self.0.split_once(ANY) else { return self == asked };
        // Le domaine commence par son point : « evilexample.com » n'en est pas un morceau.
        let name = asked.0.strip_prefix(scheme).and_then(|rest| rest.strip_suffix(domain));
        name.is_some_and(|name| !name.is_empty())
    }

    /// Le texte de l'adresse.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Cette adresse est la même, ou un de ses sous-domaines.
    pub(crate) fn covers(&self, other: &Self) -> bool {
        let [Ok(own), Ok(asked)] = [self, other].map(|address| Url::parse(address.as_str())) else { return false };
        // Une adresse IP n'a pas de sous-domaine.
        let (Some(name), Some(host)) = (own.domain(), asked.domain()) else { return self == other };
        let same_door = own.scheme() == asked.scheme() && own.port() == asked.port();
        same_door && host.strip_suffix(name).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Address> for String {
    fn from(address: Address) -> Self {
        address.0
    }
}

impl TryFrom<String> for Address {
    type Error = InvalidAddress;

    fn try_from(text: String) -> Result<Self, InvalidAddress> {
        // Les deux formes de plus se vérifient comme un site, puis se récrivent.
        if let Some((scheme, rest)) = text.split_once("://")
            && let Some(domain) = rest.strip_prefix(ANY).and_then(|rest| rest.strip_prefix('.'))
        {
            let Self(one) = format!("{scheme}://{domain}").try_into()?;
            let (scheme, domain) = one.split_once("://").ok_or(InvalidAddress::Form)?;
            let name = domain.split(':').next().unwrap_or_default();
            // « *.com » ouvrirait presque tout Internet, et une adresse IP n'a pas de sous-domaine.
            if name.contains(ANY) || !name.contains('.') || name.parse::<IpAddr>().is_ok() || local(name) {
                return Err(InvalidAddress::Form);
            }
            return Ok(Self(format!("{scheme}://{ANY}.{domain}")));
        }
        if let Some(rest) = text.strip_prefix(SOCKET) {
            let port = rest.trim_end_matches('/').rsplit_once(':').and_then(|(_, port)| port.parse::<u16>().ok());
            let port = port.filter(|port| *port > 0).ok_or(InvalidAddress::Form)?;
            let Self(site) = format!("https://{rest}").try_into()?;
            let host = site.trim_start_matches("https://").trim_end_matches(&format!(":{port}")).to_owned();
            return Ok(Self(format!("{SOCKET}{host}:{port}")));
        }
        let url = Url::parse(&text).map_err(|_| InvalidAddress::Form)?;
        let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
        if !bare || !url.username().is_empty() || url.password().is_some() {
            return Err(InvalidAddress::Form);
        }
        let host = url.host_str().ok_or(InvalidAddress::Form)?;
        // Une étoile ailleurs ne remplace rien : autant la refuser que de le laisser croire.
        if !host.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]:".contains(c)) {
            return Err(InvalidAddress::Form);
        }
        let address = Self::of(&url).ok_or(InvalidAddress::Form)?;
        if url.scheme() == "http" && !local(host) {
            return Err(InvalidAddress::Plain);
        }
        Ok(address)
    }
}

/// Le nom ou l'adresse désigne la maison, et non Internet.
fn local(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    match host.trim_matches(['[', ']']).parse() {
        Ok(ip) => private(ip),
        Err(_) => {
            !host.contains('.') || [".local", ".lan", ".home.arpa", ".internal"].iter().any(|end| host.ends_with(end))
        }
    }
}

/// Cette adresse n'existe pas sur Internet.
pub(crate) fn private(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    let v4 = |ip: Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        ip.is_private()
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_multicast()
            || a == 0
            || a >= 240
            || (a == 100 && (64..128).contains(&b))
    };
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => {
            let parts = ip.segments();
            let embedded = |high: u16, low: u16| v4(Ipv4Addr::from((u32::from(high) << 16) | u32::from(low)));
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                // Une adresse IPv4 de la maison, cachée par une passerelle.
                || (parts[..6] == [0x64, 0xff9b, 0, 0, 0, 0] && embedded(parts[6], parts[7]))
                || (parts[0] == 0x2002 && embedded(parts[1], parts[2]))
        }
    }
}

/// Cette adresse est celle d'une machine de la maison. En IPv6, un appareil de la
/// maison peut avoir une adresse d'Internet : il partage alors le réseau de ce serveur.
pub fn at_home(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    private(ip) || matches!(ip, IpAddr::V6(ip) if own_address(ip).is_some_and(|own| same_network(own, ip)))
}

fn same_network(one: Ipv6Addr, other: Ipv6Addr) -> bool {
    one.to_bits() >> 64 == other.to_bits() >> 64
}

/// L'adresse de cette machine d'où partirait un message vers celle-ci. Rien n'est envoyé.
fn own_address(to: Ipv6Addr) -> Option<Ipv6Addr> {
    let socket = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((to, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V6(own) => Some(own),
        IpAddr::V4(_) => None,
    }
}

/// Un nom d'Internet ne peut pas mener à la maison.
fn reachable(host: &str, ip: IpAddr) -> bool {
    local(host) || !private(ip)
}

/// Cherche un nom. Un nom d'Internet ne peut pas mener au réseau de la maison,
/// que la personne n'a pas accepté d'ouvrir.
struct Resolver;

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move { Ok(Box::new(addresses(name.as_str(), 0).await?.into_iter()) as Addrs) })
    }
}

/// Les adresses d'un nom, sans celles de la maison pour un nom d'Internet.
pub(crate) async fn addresses(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let found = tokio::net::lookup_host((host, port)).await?;
    Ok(found.filter(|found| reachable(host, found.ip())).collect())
}

/// Le même chiffrement que l'interface du serveur. L'autre choix de rustls,
/// aws-lc, demande un compilateur C et CMake à qui compile Genkano.
#[expect(deprecated, reason = "rustls déconseille ring, qui n'a pas d'algorithme post-quantique")]
pub(crate) fn cryptography() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Vérifie les serveurs avec ces autorités.
pub(crate) fn tls(roots: RootCertStore) -> Result<Arc<ClientConfig>, String> {
    let config = ClientConfig::builder_with_provider(cryptography())
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Fait les demandes de toutes les extensions. Il ne garde rien entre deux.
pub(crate) fn client(roots: RootCertStore) -> Result<Client, String> {
    let client = Client::builder()
        .tls_backend_preconfigured(ClientConfig::clone(&*tls(roots)?))
        .dns_resolver(Arc::new(Resolver))
        .redirect(redirect::Policy::none())
        .no_proxy()
        .timeout(TIMEOUT)
        .user_agent("genkano");
    client.build().map_err(|error| error.to_string())
}

pub(crate) fn public_roots() -> RootCertStore {
    RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }
}

/// Lit ce que GitHub publie pour Genkano lui-même. La réponse peut renvoyer
/// ailleurs : un fichier est gardé sur un autre serveur, et un dépôt peut déménager.
pub async fn download(url: &str, max: usize) -> Result<Vec<u8>, String> {
    download_within(url, max, DOWNLOAD).await
}

/// Comme [`download`], pour un gros fichier qui demande plus de temps.
pub async fn download_within(url: &str, max: usize, time: Duration) -> Result<Vec<u8>, String> {
    let client = client(public_roots())?;
    let mut url = Url::parse(url).map_err(|error| error.to_string())?;
    for _ in 0..=MAX_HOPS {
        let asked = client.get(url.clone()).timeout(time);
        let response = asked.send().await.map_err(|error| error.to_string())?;
        if !response.status().is_redirection() {
            return read(response, max).await;
        }
        let next = response.headers().get(LOCATION).and_then(|next| next.to_str().ok());
        url = next.and_then(|next| elsewhere(&url, next)).ok_or("renvoi refusé")?;
    }
    Err("trop de renvois".into())
}

/// Où mène un renvoi. Il ne quitte jamais une connexion chiffrée, et ne mène pas
/// à la maison.
fn elsewhere(from: &Url, next: &str) -> Option<Url> {
    let next = from.join(next).ok()?;
    (next.scheme() == "https" && !local(next.host_str()?)).then_some(next)
}

async fn read(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    if !response.status().is_success() {
        return Err(format!("réponse {}", response.status()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if body.len() + chunk.len() > max {
            return Err("réponse trop longue".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Une demande vérifiée, prête à partir.
#[derive(Debug)]
pub(crate) struct Prepared {
    pub(crate) address: Address,
    request: reqwest::Request,
}

impl TryFrom<network::Request> for Prepared {
    type Error = network::Refusal;

    fn try_from(asked: network::Request) -> Result<Self, network::Refusal> {
        use network::Refusal;
        if asked.body.len() > MAX_BODY || asked.url.len() > MAX_URL || asked.headers.len() > MAX_HEADERS {
            return Err(Refusal::TooBig);
        }
        let url = Url::parse(&asked.url).map_err(|_| Refusal::Invalid)?;
        let address = Address::of(&url).ok_or(Refusal::Invalid)?;
        let mut headers = HeaderMap::new();
        for types::Header { name, value } in asked.headers {
            let name = HeaderName::try_from(name).map_err(|_| Refusal::Invalid)?;
            if RESERVED.contains(&name.as_str())
                || ["proxy-", "sec-websocket-"].iter().any(|start| name.as_str().starts_with(start))
            {
                return Err(Refusal::Invalid);
            }
            headers.append(name, HeaderValue::try_from(value).map_err(|_| Refusal::Invalid)?);
        }
        if headers.iter().map(|(name, value)| name.as_str().len() + value.len()).sum::<usize>() > MAX_BODY {
            return Err(Refusal::TooBig);
        }
        let method = match asked.method {
            network::Method::Get => Method::GET,
            network::Method::Post => Method::POST,
            network::Method::Put => Method::PUT,
            network::Method::Patch => Method::PATCH,
            network::Method::Delete => Method::DELETE,
        };
        let mut request = reqwest::Request::new(method, url);
        *request.headers_mut() = headers;
        if !asked.body.is_empty() {
            *request.body_mut() = Some(asked.body.into());
        }
        Ok(Self { address, request })
    }
}

impl Prepared {
    /// L'adresse complète et les en-têtes.
    pub(crate) fn parts(self) -> (Url, HeaderMap) {
        (self.request.url().clone(), self.request.headers().clone())
    }

    /// Envoie la demande avec le jeton d'un compte, à la place de celui que
    /// l'extension aurait écrit.
    pub(crate) async fn send_as(
        self,
        client: Client,
        account: LinkedAccount,
    ) -> Result<types::Response, types::RequestFailure> {
        let Self { address, request: unsigned } = self;
        let signed = async || {
            let access = account.access().await.ok()?;
            let mut request = unsigned.try_clone()?;
            account.sign(&access, &mut request).ok()?;
            Some((access, Self { address: address.clone(), request }))
        };
        let (access, first) = signed().await.ok_or(types::RequestFailure::Unreachable)?;
        let response = first.send(client.clone()).await?;
        if !account.rejects(response.status, &response.body) {
            return Ok(response);
        }
        // Refusé avant sa fin : un jeton neuf suffit d'habitude.
        account.refused(&access).await;
        let Some((_, again)) = signed().await else { return Ok(response) };
        again.send(client).await
    }

    pub(crate) async fn send(self, client: Client) -> Result<types::Response, types::RequestFailure> {
        let mut response = client.execute(self.request).await.map_err(failure)?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failure)? {
            if body.len() + chunk.len() > MAX_RESPONSE {
                return Err(types::RequestFailure::TooBig);
            }
            body.extend_from_slice(&chunk);
        }
        let text = |(name, value): (&HeaderName, &HeaderValue)| {
            Some(types::Header { name: name.as_str().into(), value: value.to_str().ok()?.into() })
        };
        let headers = response.headers().iter().filter_map(text).collect();
        Ok(types::Response { status: response.status().as_u16(), headers, body })
    }
}

fn failure(error: reqwest::Error) -> types::RequestFailure {
    let slow = error.is_timeout();
    // Une adresse peut porter un jeton.
    tracing::debug!(error = %error.without_url(), "demande d'une extension échouée");
    if slow { types::RequestFailure::TooSlow } else { types::RequestFailure::Unreachable }
}

#[cfg(test)]
mod tests {
    use rustls::ServerConfig;
    use rustls_pki_types::PrivatePkcs8KeyDer;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn address(text: &str) -> Result<Address, InvalidAddress> {
        text.to_owned().try_into()
    }

    fn asked(url: &str, header: &str) -> Result<Prepared, network::Refusal> {
        let headers = vec![types::Header { name: header.into(), value: "a".into() }];
        network::Request { method: network::Method::Get, url: url.into(), headers, body: Vec::new() }.try_into()
    }

    #[test]
    fn a_visitor_from_the_internet_is_not_at_home() {
        for home in ["127.0.0.1", "192.168.1.4", "::ffff:10.0.0.2", "fd00::1", "fe80::1", "100.100.1.2"] {
            assert!(at_home(home.parse().unwrap()), "{home}");
        }
        for away in ["8.8.8.8", "::ffff:203.0.113.4", "2606:4700::1"] {
            assert!(!at_home(away.parse().unwrap()), "{away}");
        }
        let [own, near, far] =
            ["2001:db8:1:2::1", "2001:db8:1:2:a::9", "2001:db8:1:3::1"].map(|ip| ip.parse().unwrap());
        assert!(same_network(own, near) && !same_network(own, far));
    }

    #[test]
    fn an_address_is_one_server() {
        for (text, kept) in [
            ("https://API.example.com", "https://api.example.com"),
            ("https://api.example.com:443/", "https://api.example.com"),
            ("https://api.example.com:8443", "https://api.example.com:8443"),
            ("http://192.168.1.4", "http://192.168.1.4"),
            ("http://pont.local", "http://pont.local"),
            ("http://[fd00::1]:80", "http://[fd00::1]"),
            ("http://localhost:3000", "http://localhost:3000"),
        ] {
            assert_eq!(address(text).unwrap().as_str(), kept);
        }
        for text in [
            "api.example.com",
            "https://a.example/v1",
            "https://a.example?b",
            "https://a@b.example",
            "ftp://a",
            "file:///etc",
            "https://*",
        ] {
            assert_eq!(address(text), Err(InvalidAddress::Form), "{text}");
        }
        for text in ["http://api.example.com", "http://8.8.8.8", "http://local.example.com"] {
            assert_eq!(address(text), Err(InvalidAddress::Plain), "{text}");
        }
    }

    #[test]
    fn a_star_names_the_subdomains_of_a_whole_domain() {
        let permits = |one: &str, asked: &Address| address(one).unwrap().permits(asked);
        let site = |text: &str| address(text).unwrap();
        for (one, asked) in [
            ("https://*.Example.com", "https://api.example.com"),
            ("https://*.example.com", "https://a.b.example.com"),
            ("https://*.example.com:8443", "https://a.example.com:8443"),
            ("https://example.com", "https://example.com"),
        ] {
            assert!(permits(one, &site(asked)), "{one} {asked}");
        }
        for (one, asked) in [
            ("https://*.example.com", "https://example.com"),
            ("https://*.example.com", "https://evilexample.com"),
            ("https://*.example.com", "https://a.example.com.evil.net"),
            ("https://*.example.com", "https://a.example.com:8443"),
            ("https://example.com", "https://a.example.com"),
            ("https://*.example.com", "tls://a.example.com:443"),
        ] {
            assert!(!permits(one, &site(asked)), "{one} {asked}");
        }
        let broker = |host| Address::socket(host, 8883).unwrap();
        assert!(permits("tls://*.example.com:8883", &broker("m1.Example.com")));
        assert!(permits("tls://m1.example.com:443", &Address::socket("m1.example.com", 443).unwrap()));
        assert!(!permits("tls://*.example.com:8884", &broker("m1.example.com")));
        for host in ["*.example.com", "a/b", "moi@a.example.com", "", "a:1"] {
            assert_eq!(Address::socket(host, 8883), None, "{host}");
        }
        for text in [
            "https://*.com",
            "https://*",
            "https://*.*.example.com",
            "https://a.*.example.com",
            "https://*example.com",
            "https://*.1.2.3.4",
            "https://*.maison.local",
            "tls://a.example.com",
            "tls://a.example.com:0",
            "tls://a.example.com:8883/b",
            "ftp://*.example.com",
        ] {
            assert_eq!(address(text), Err(InvalidAddress::Form), "{text}");
        }
        for text in ["https://*.example.com", "tls://*.example.com:8883", "tls://a.example.com:443"] {
            assert_eq!(address(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn a_domain_covers_its_own_names_only() {
        let covers = |one: &str, other: &str| address(one).unwrap().covers(&address(other).unwrap());
        let service = "https://service.example.net";
        assert!(covers(service, service));
        assert!(covers(service, "https://eu.a.service.example.net"));
        for other in [
            "https://service.example.net.evil.example",
            "https://evilservice.example.net",
            "https://example.net",
            "https://a.service.example.net:8443",
            "https://127.0.0.1",
        ] {
            assert!(!covers(service, other), "{other}");
        }
        assert!(covers("http://127.0.0.1:80", "http://127.0.0.1"));
        assert!(!covers("http://127.0.0.1", "http://10.127.0.0.1.local"));
        assert!(!covers("http://127.0.0.1", "http://127.0.0.2"));
    }

    #[test]
    fn a_request_names_its_real_server() {
        let server = |url| asked(url, "accept").unwrap().address.0;
        assert_eq!(server("https://api.example.com@evil.example/"), "https://evil.example");
        assert_eq!(server("https://api.example.com.evil.example"), "https://api.example.com.evil.example");
        assert_eq!(server("http://0x7f.1/"), "http://127.0.0.1");
        for header in ["Host", "transfer-encoding", "Proxy-Authorization", "a b", ""] {
            assert_eq!(asked("https://a.example", header).unwrap_err(), network::Refusal::Invalid, "{header}");
        }
        assert!(asked("file:///etc/passwd", "accept").is_err());
    }

    #[test]
    fn home_addresses_are_recognised() {
        for ip in [
            "10.0.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.1",
            "64:ff9b::7f00:1",
            "2002:c0a8:101::1",
        ] {
            assert!(private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.128.0.1", "2606:4700::1111", "::ffff:8.8.8.8", "64:ff9b::808:808"] {
            assert!(!private(ip.parse().unwrap()), "{ip}");
        }
    }

    /// Répond à une demande chiffrée, avec un certificat fait pour l'essai.
    async fn server() -> (u16, RootCertStore) {
        let made = rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(made.cert.der().clone()).unwrap();
        let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()).into();
        let config = ServerConfig::builder_with_provider(cryptography())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key)
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let Ok(mut stream) = acceptor.accept(stream).await else { continue };
                let _ = stream.read(&mut [0; 4096]).await;
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok").await;
                let _ = stream.shutdown().await;
            }
        });
        (port, roots)
    }

    #[tokio::test]
    async fn certificates_are_checked() {
        let (port, roots) = server().await;
        let ask = async |roots| {
            let request = asked(&format!("https://localhost:{port}/"), "accept").unwrap();
            request.send(client(roots).unwrap()).await
        };
        assert_eq!(ask(roots).await.unwrap().body, b"ok");
        assert!(matches!(ask(public_roots()).await, Err(types::RequestFailure::Unreachable)));
    }

    #[test]
    fn a_download_stays_encrypted_and_outside() {
        let from = Url::parse("https://github.com/a/b.wasm").unwrap();
        for (next, kept) in [
            ("https://files.example.com/b", Some("https://files.example.com/b")),
            ("/c", Some("https://github.com/c")),
            ("http://files.example.com/b", None),
            ("https://192.168.1.1/", None),
            ("https://pont.local/", None),
            ("file:///etc/passwd", None),
        ] {
            assert_eq!(elsewhere(&from, next).as_ref().map(Url::as_str), kept, "{next}");
        }
    }

    #[test]
    fn an_internet_name_cannot_lead_home() {
        let [home, internet] = ["192.168.1.1", "8.8.8.8"].map(|ip| ip.parse().unwrap());
        assert!(!reachable("api.example.com", home));
        assert!(reachable("api.example.com", internet));
        assert!(reachable("pont.local", home));
    }
}
