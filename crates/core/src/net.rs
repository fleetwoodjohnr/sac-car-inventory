//! Local network: which addresses this computer has, who may connect, the local HTTPS
//! certificate authority, mDNS (sac-car-inventory.local) and the phone QR code.

use crate::error::{AppError, AppResult};
use serde::Serialize;
use std::net::IpAddr;
use std::path::Path;

#[derive(Serialize, Clone, Debug, Default)]
pub struct LanStatus {
    pub enabled: bool,
    pub http_url: Option<String>,
    pub https_url: Option<String>,
    pub mdns_url: Option<String>,
    pub mdns_https_url: Option<String>,
    pub addresses: Vec<String>,
    pub error: Option<String>,
    pub ca_fingerprint: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Iface {
    pub name: String,
    pub ip: String,
}

/// IPv4 addresses on real network interfaces (no loopback, link-local or VPN tunnels first).
pub fn interfaces() -> Vec<Iface> {
    let mut out: Vec<Iface> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && !i.is_link_local() && i.ip().is_ipv4())
        .map(|i| Iface { name: i.name.clone(), ip: i.ip().to_string() })
        .collect();
    out.sort_by_key(|i| {
        (
            !is_private(&i.ip.parse().unwrap_or(IpAddr::from([0, 0, 0, 0]))),
            i.name.starts_with("docker") || i.name.starts_with("virbr") || i.name.starts_with("tun"),
            i.name.clone(),
        )
    });
    out
}

/// `scheme://host/`, leaving out the port when it's the scheme's default (80 / 443), so phones
/// can open plain `http://sac-car-inventory.local/`.
pub fn url(scheme: &str, host: &str, port: u16) -> String {
    match (scheme, port) {
        ("http", 80) | ("https", 443) => format!("{scheme}://{host}/"),
        _ => format!("{scheme}://{host}:{port}/"),
    }
}

pub fn is_private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            v.is_private() || v.is_loopback() || v.is_link_local() || (v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]))
        }
        IpAddr::V6(v) => {
            v.is_loopback()
                || (v.segments()[0] & 0xfe00) == 0xfc00
                || (v.segments()[0] & 0xffc0) == 0xfe80
                || v.to_ipv4_mapped().is_some_and(|m| is_private(&IpAddr::V4(m)))
        }
    }
}

/// On the public internet. For addresses people type or import (web pages, photos): those must
/// never lead to this computer or a device on the dealership network.
pub fn is_public(ip: &IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(is_private(&IpAddr::V4(v)) || a == 0 || a >= 224 || (a, b, c) == (192, 0, 0) || (a == 198 && b & 0xfe == 18))
        }
        // Global unicast, without the ranges that carry an IPv4 address inside (Teredo, 6to4).
        IpAddr::V6(v) => {
            let s = v.segments();
            s[0] & 0xe000 == 0x2000 && (s[0], s[1]) != (0x2001, 0) && s[0] != 0x2002
        }
    }
}

pub fn parse_cidr(s: &str) -> Option<(IpAddr, u8)> {
    let (ip, bits) = s.trim().split_once('/').unwrap_or((s.trim(), ""));
    let ip: IpAddr = ip.parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let bits = if bits.is_empty() { max } else { bits.parse().ok()? };
    (bits <= max).then_some((ip, bits))
}

fn in_cidr(ip: &IpAddr, (net, bits): (IpAddr, u8)) -> bool {
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
            (u32::from(*a) & mask) == (u32::from(b) & mask)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
            (u128::from(*a) & mask) == (u128::from(b) & mask)
        }
        (IpAddr::V6(a), _) => a.to_ipv4_mapped().is_some_and(|m| in_cidr(&IpAddr::V4(m), (net, bits))),
        _ => false,
    }
}

/// May this client address use the server? Loopback always; otherwise private networks, or
/// only the configured networks when any are listed. Never the public internet.
pub fn client_allowed(ip: &IpAddr, allowed: &[String]) -> bool {
    if ip.is_loopback() || ip.to_canonical().is_loopback() {
        return true;
    }
    if allowed.is_empty() {
        return is_private(ip);
    }
    allowed.iter().filter_map(|n| parse_cidr(n)).any(|n| in_cidr(ip, n))
}

// ---------------------------------------------------------------- TLS

const CA_CN: &str = "Surratt Auto Inventory Manager Local CA";

fn ca_params() -> AppResult<rcgen::CertificateParams> {
    let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).map_err(tls_err)?;
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Constrained(0));
    p.distinguished_name.push(rcgen::DnType::CommonName, CA_CN);
    p.distinguished_name.push(rcgen::DnType::OrganizationName, "Surratt Auto");
    p.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign, rcgen::KeyUsagePurpose::CrlSign];
    // Valid for a long time so a wrong clock or a forgotten renewal doesn't break phones.
    p.not_before = rcgen::date_time_ymd(2024, 1, 1);
    p.not_after = rcgen::date_time_ymd(2045, 1, 1);
    Ok(p)
}

/// What a new authority may vouch for: this computer's names and private addresses, nothing on the
/// internet, so a stolen key can't imitate other websites to phones that trust it. An authority made
/// before 0.3.4 stays as it is: phones already trust it.
fn private_only(extra_hosts: &[String]) -> rcgen::NameConstraints {
    use rcgen::{CidrSubnet, GeneralSubtree};
    let names = ["local", "localhost"].into_iter().map(String::from).chain(extra_hosts.iter().cloned()).map(GeneralSubtree::DnsName);
    // The ranges `is_private` accepts.
    let nets =
        ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "127.0.0.0/8", "169.254.0.0/16", "100.64.0.0/10", "::1", "fc00::/7", "fe80::/10"];
    let nets = nets.into_iter().filter_map(parse_cidr).map(|(ip, bits)| GeneralSubtree::IpAddress(CidrSubnet::from_addr_prefix(ip, bits)));
    rcgen::NameConstraints { permitted_subtrees: names.chain(nets).collect(), excluded_subtrees: vec![] }
}

fn tls_err(e: impl std::fmt::Display) -> AppError {
    AppError::Other(format!("Certificate error: {e}"))
}

fn write_private(path: &Path, data: &str) -> AppResult<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(path)?, data.as_bytes())?;
    Ok(())
}

pub struct Tls {
    pub cert_pem: String,
    pub key_pem: String,
    pub ca_pem: String,
    pub ca_fingerprint: String,
}

/// The local CA (made once, kept in tls/) and a fresh server certificate for this computer's
/// current names and addresses, signed by it. Phones trust the CA once.
pub fn certificates(dir: &Path, hostname: &str, extra_hosts: &[String], ips: &[String]) -> AppResult<Tls> {
    std::fs::create_dir_all(dir)?;
    let (ca_key_path, ca_path) = (dir.join("ca-key.pem"), dir.join("ca.pem"));
    let ca_key = match std::fs::read_to_string(&ca_key_path).ok().and_then(|p| rcgen::KeyPair::from_pem(&p).ok()) {
        Some(k) if ca_path.exists() => k,
        _ => {
            let k = rcgen::KeyPair::generate().map_err(tls_err)?;
            let mut p = ca_params()?;
            p.name_constraints = Some(private_only(extra_hosts));
            let cert = p.self_signed(&k).map_err(tls_err)?;
            write_private(&ca_key_path, &k.serialize_pem())?;
            std::fs::write(&ca_path, cert.pem())?;
            k
        }
    };
    let ca_pem = std::fs::read_to_string(&ca_path)?;
    let issuer = rcgen::Issuer::new(ca_params()?, &ca_key);
    let mut names = vec![format!("{hostname}.local"), "localhost".to_string()];
    names.extend(extra_hosts.iter().cloned());
    names.dedup();
    let mut p = rcgen::CertificateParams::new(names).map_err(tls_err)?;
    for ip in ips.iter().map(String::as_str).chain(["127.0.0.1"]) {
        // One address outside the authority's limits would make phones refuse the whole certificate.
        if let Some(a) = ip.parse::<IpAddr>().ok().filter(is_private) {
            p.subject_alt_names.push(rcgen::SanType::IpAddress(a));
        }
    }
    p.distinguished_name.push(rcgen::DnType::CommonName, format!("{hostname}.local"));
    p.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    // Apple requires server certificates to last at most 825 days.
    let now = chrono::Utc::now();
    let ymd = |d: chrono::DateTime<chrono::Utc>| {
        rcgen::date_time_ymd(chrono::Datelike::year(&d), chrono::Datelike::month(&d) as u8, chrono::Datelike::day(&d) as u8)
    };
    p.not_before = ymd(now - chrono::Duration::days(2));
    p.not_after = ymd(now + chrono::Duration::days(800));
    let key = rcgen::KeyPair::generate().map_err(tls_err)?;
    let cert = p.signed_by(&key, &issuer).map_err(tls_err)?;
    let der = pem_der(&ca_pem).unwrap_or_default();
    let fp = sha2::Digest::finalize(<sha2::Sha256 as sha2::Digest>::new_with_prefix(&der));
    let fingerprint = fp.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    Ok(Tls { cert_pem: format!("{}{}", cert.pem(), ca_pem), key_pem: key.serialize_pem(), ca_pem, ca_fingerprint: fingerprint })
}

fn pem_der(pem: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    base64::engine::general_purpose::STANDARD.decode(body).ok()
}

/// The CA as DER (.cer), the form iPhones and Android install as a profile.
pub fn ca_der(dir: &Path) -> AppResult<Vec<u8>> {
    let pem = std::fs::read_to_string(dir.join("ca.pem")).map_err(|_| AppError::not_found("The local certificate"))?;
    pem_der(&pem).ok_or_else(|| AppError::Other("The local certificate is unreadable.".into()))
}

// ---------------------------------------------------------------- mDNS

/// Advertise <hostname>.local and an _http._tcp service. Keep the daemon alive while serving.
pub fn advertise(hostname: &str, ips: &[String], port: u16) -> AppResult<mdns_sd::ServiceDaemon> {
    let d = mdns_sd::ServiceDaemon::new().map_err(|e| AppError::Other(format!("mDNS: {e}")))?;
    let addrs: Vec<IpAddr> = ips.iter().filter_map(|i| i.parse().ok()).collect();
    let info = mdns_sd::ServiceInfo::new(
        "_http._tcp.local.",
        "Surratt Auto Inventory",
        &format!("{hostname}.local."),
        &addrs[..],
        port,
        &[("path", "/")][..],
    )
    .map_err(|e| AppError::Other(format!("mDNS: {e}")))?;
    d.register(info).map_err(|e| AppError::Other(format!("mDNS: {e}")))?;
    Ok(d)
}

// ---------------------------------------------------------------- QR

pub fn qr_svg(text: &str) -> AppResult<String> {
    let code = qrcode::QrCode::new(text.as_bytes()).map_err(|e| AppError::Other(e.to_string()))?;
    Ok(code.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_may_connect() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(client_allowed(&ip("127.0.0.1"), &[]));
        assert!(client_allowed(&ip("192.168.1.20"), &[]));
        assert!(client_allowed(&ip("::ffff:10.0.0.5"), &[]));
        assert!(!client_allowed(&ip("8.8.8.8"), &[]), "never the public internet by default");
        let only = vec!["192.168.50.0/24".to_string()];
        assert!(client_allowed(&ip("192.168.50.7"), &only));
        assert!(!client_allowed(&ip("192.168.1.20"), &only));
        assert!(parse_cidr("10.0.0.0/33").is_none());
    }

    #[test]
    fn what_counts_as_public() {
        let public = |s: &str| is_public(&s.parse::<IpAddr>().unwrap());
        for ip in ["8.8.8.8", "142.250.80.46", "2607:f8b0:4006:80f::200e"] {
            assert!(public(ip), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "172.20.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.251",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "ff02::fb",
            "::ffff:192.168.1.1",
            "2002:c0a8:0101::1",
            "64:ff9b::c0a8:101",
        ] {
            assert!(!public(ip), "{ip}");
        }
    }

    #[test]
    fn urls_leave_out_default_ports() {
        assert_eq!(url("http", "sac-car-inventory.local", 80), "http://sac-car-inventory.local/");
        assert_eq!(url("https", "10.0.0.5", 443), "https://10.0.0.5/");
        assert_eq!(url("http", "10.0.0.5", 8080), "http://10.0.0.5:8080/");
        assert_eq!(url("https", "x.local", 80), "https://x.local:80/");
    }

    #[test]
    fn certificates_keep_the_ca() {
        let dir = tempfile::tempdir().unwrap();
        let a = certificates(dir.path(), "sac-car-inventory", &[], &["192.168.1.20".into()]).unwrap();
        let b = certificates(dir.path(), "sac-car-inventory", &[], &["192.168.1.21".into()]).unwrap();
        assert_eq!(a.ca_pem, b.ca_pem, "phones trust the CA once; new addresses get new server certificates");
        assert_ne!(a.cert_pem, b.cert_pem);
        assert!(ca_der(dir.path()).unwrap().len() > 300);
        assert!(qr_svg("http://sac-car-inventory.local/").unwrap().contains("<svg"));
    }

    /// Phones accept this computer's certificate, but nothing its authority says about the internet.
    #[test]
    fn a_new_authority_only_covers_the_local_network() {
        use rustls::client::WebPkiServerVerifier;
        use rustls::client::danger::ServerCertVerifier;
        use rustls::pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject};
        let dir = tempfile::tempdir().unwrap();
        // A public address on this computer is left out rather than spoiling the certificate.
        let ips = ["192.168.1.20".to_string(), "8.8.4.4".to_string()];
        let t = certificates(dir.path(), "sac-car-inventory", &["cars.lan".into()], &ips).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(ca_der(dir.path()).unwrap().into()).unwrap();
        #[allow(deprecated)]
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let phone = WebPkiServerVerifier::builder_with_provider(roots.into(), provider).build().unwrap();
        let accepts = |cert: &CertificateDer<'_>, name: &str| {
            phone.verify_server_cert(cert, &[], &ServerName::try_from(name.to_string()).unwrap(), &[], UnixTime::now()).is_ok()
        };
        let mine = CertificateDer::from_pem_slice(t.cert_pem.as_bytes()).unwrap();
        for name in ["sac-car-inventory.local", "cars.lan", "192.168.1.20", "127.0.0.1"] {
            assert!(accepts(&mine, name), "{name}");
        }
        // Someone who stole the authority's key makes a certificate for another site.
        let key = rcgen::KeyPair::from_pem(&std::fs::read_to_string(dir.path().join("ca-key.pem")).unwrap()).unwrap();
        let forged = |name: &str| {
            let p = rcgen::CertificateParams::new(vec![name.to_string()]).unwrap();
            let cert = p.signed_by(&rcgen::KeyPair::generate().unwrap(), &rcgen::Issuer::new(ca_params().unwrap(), &key)).unwrap();
            accepts(cert.der(), name)
        };
        assert!(forged("other.local"), "the forgery itself is sound");
        assert!(!forged("www.example.com") && !forged("8.8.8.8"));
    }
}
