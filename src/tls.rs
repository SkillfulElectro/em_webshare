use anyhow::Result;
use axum_server::tls_rustls::RustlsConfig;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use std::{fs, io::Write, net::IpAddr, path::Path};

pub fn fingerprint(pem: &str) -> Result<String> {
    use rustls::pki_types::{pem::PemObject, CertificateDer};
    let certs = CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    anyhow::ensure!(certs.len() == 1, "Paste exactly one public CA certificate");
    let hash = ring::digest::digest(&ring::digest::SHA256, certs[0].as_ref());
    Ok(hash
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":"))
}

type Authority = (String, String);

/// One stored host CA: its public certificate and matching private key.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct StoredCa {
    pub certificate: String,
    pub key: String,
}

impl StoredCa {
    pub fn fingerprint(&self) -> Result<String> {
        fingerprint(&self.certificate)
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Keyring {
    #[serde(default)]
    authorities: Vec<StoredCa>,
    /// Index of the authority the next room will serve.
    #[serde(default)]
    active: usize,
}

fn keyring_path(dir: &Path) -> std::path::PathBuf {
    dir.join("authorities.json")
}

/// Reads the store, importing a single-CA file from an older version.
fn read_keyring(dir: &Path) -> Result<Keyring> {
    match fs::read(keyring_path(dir)) {
        Ok(bytes) => {
            let mut ring: Keyring = serde_json::from_slice(&bytes)?;
            if ring.authorities.is_empty() {
                ring.active = 0;
            } else {
                ring.active = ring.active.min(ring.authorities.len() - 1);
            }
            Ok(ring)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Older versions kept exactly one CA in `authority.json`.
            match fs::read(dir.join("authority.json")) {
                Ok(bytes) => {
                    let (certificate, key) = serde_json::from_slice::<Authority>(&bytes)?;
                    Ok(Keyring {
                        authorities: vec![StoredCa { certificate, key }],
                        active: 0,
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Keyring::default()),
                Err(e) => Err(e.into()),
            }
        }
        Err(e) => Err(e.into()),
    }
}

fn write_keyring(dir: &Path, ring: &Keyring) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&serde_json::to_vec(ring)?)?;
    file.as_file().sync_all()?;
    file.persist(keyring_path(dir))?;
    Ok(())
}

/// The certificates the host can serve, in stored order, and the active one.
pub fn list_cas(dir: &Path) -> Result<(Vec<StoredCa>, usize)> {
    let ring = read_keyring(dir)?;
    Ok((ring.authorities, ring.active))
}

/// Chooses which stored certificate the next room serves.
pub fn select_ca(dir: &Path, index: usize) -> Result<()> {
    let mut ring = read_keyring(dir)?;
    anyhow::ensure!(index < ring.authorities.len(), "That certificate is gone");
    ring.active = index;
    write_keyring(dir, &ring)
}

/// Removes a stored certificate. The last one cannot be removed while it is
/// the only authority, so a room always has something to serve.
pub fn remove_ca(dir: &Path, index: usize) -> Result<()> {
    let mut ring = read_keyring(dir)?;
    anyhow::ensure!(ring.authorities.len() > 1, "Keep at least one certificate");
    anyhow::ensure!(index < ring.authorities.len(), "That certificate is gone");
    ring.authorities.remove(index);
    if ring.active >= ring.authorities.len() {
        ring.active = ring.authorities.len() - 1;
    } else if index < ring.active {
        ring.active -= 1;
    }
    write_keyring(dir, &ring)
}

fn active_ca(dir: &Path) -> Result<Option<StoredCa>> {
    let ring = read_keyring(dir)?;
    Ok(ring.authorities.get(ring.active).cloned())
}

/// Creates a CA unless one is stored, keeping the existing certificate so
/// peers that already trust it continue to work.
fn ensure_ca(dir: &Path) -> Result<StoredCa> {
    if let Some(ca) = active_ca(dir)? {
        return Ok(ca);
    }
    create_ca(dir)
}

/// Adds a fresh CA and makes it the active one.
fn create_ca(dir: &Path) -> Result<StoredCa> {
    let key = KeyPair::generate()?;
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, "EMWebShare local CA");
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    let ca = StoredCa {
        certificate: params.self_signed(&key)?.pem(),
        key: key.serialize_pem(),
    };
    let mut ring = read_keyring(dir)?;
    ring.authorities.push(ca.clone());
    ring.active = ring.authorities.len() - 1;
    write_keyring(dir, &ring)?;
    Ok(ca)
}

pub fn generate_ca(dir: &Path, replace: bool) -> Result<String> {
    let ca = if replace {
        create_ca(dir)?
    } else {
        ensure_ca(dir)?
    };
    Ok(ca.certificate)
}

/// Everything a listener needs for TLS: the rustls config for TCP, the same
/// certificate and key in the form QUIC expects, and the public CA in PEM form.
pub struct Identity {
    pub tls: RustlsConfig,
    pub chain: Vec<rustls::pki_types::CertificateDer<'static>>,
    pub key: rustls::pki_types::PrivateKeyDer<'static>,
    pub ca: String,
}

pub async fn prepare(dir: &Path, addresses: &[IpAddr]) -> Result<Identity> {
    fs::create_dir_all(dir)?;
    signed_identity(ensure_ca(dir)?, addresses).await
}

async fn signed_identity(ca: StoredCa, addresses: &[IpAddr]) -> Result<Identity> {
    let (pem, key) = (ca.certificate, ca.key);
    let root_key = KeyPair::from_pem(&key)?;
    let issuer = CertificateParams::from_ca_cert_pem(&pem)?.self_signed(&root_key)?;
    let leaf_key = KeyPair::generate()?;
    let params = host_names(addresses)?;
    let leaf = params.signed_by(&leaf_key, &issuer, &root_key)?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let chain_pem = leaf.pem() + &pem;
    let key_pem = leaf_key.serialize_pem();
    let config =
        RustlsConfig::from_pem(chain_pem.clone().into_bytes(), key_pem.as_bytes().to_vec()).await?;
    use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
    let chain = CertificateDer::pem_slice_iter(chain_pem.as_bytes())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes())?;
    Ok(Identity {
        tls: config,
        chain,
        key,
        ca: pem,
    })
}

fn host_names(addresses: &[IpAddr]) -> Result<CertificateParams> {
    let mut names = vec!["localhost".to_owned(), "127.0.0.1".to_owned()];
    names.extend(addresses.iter().map(ToString::to_string));
    names.sort();
    names.dedup();
    Ok(CertificateParams::new(names)?)
}

/// Even a redirect from HTTPS needs a certificate. Reuse a configured CA so
/// devices that already trust the host can get the redirect. Plain hosting
/// otherwise uses an in-memory certificate and does not touch the CA store.
pub async fn redirect_tls(dir: &Path, addresses: &[IpAddr]) -> Result<RustlsConfig> {
    if let Ok(Some(ca)) = active_ca(dir) {
        if let Ok(identity) = signed_identity(ca, addresses).await {
            return Ok(identity.tls);
        }
    }
    let key = KeyPair::generate()?;
    let cert = host_names(addresses)?.self_signed(&key)?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(RustlsConfig::from_pem(cert.pem().into_bytes(), key.serialize_pem().into_bytes()).await?)
}

#[cfg(test)]
#[test]
fn certificates_are_kept_selected_and_removed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert!(list_cas(dir.path())?.0.is_empty());
    let first = generate_ca(dir.path(), false)?;
    // A second prepare keeps the existing certificate rather than replacing it.
    assert_eq!(generate_ca(dir.path(), false)?, first);
    let (list, active) = list_cas(dir.path())?;
    assert_eq!((list.len(), active), (1, 0));

    let second = generate_ca(dir.path(), true)?;
    assert_ne!(first, second);
    let (list, active) = list_cas(dir.path())?;
    assert_eq!((list.len(), active), (2, 1));
    assert_eq!(list[1].certificate, second);

    select_ca(dir.path(), 0)?;
    assert_eq!(list_cas(dir.path())?.1, 0);

    // The selected certificate is not the removed one, so the selection holds.
    remove_ca(dir.path(), 1)?;
    let (list, active) = list_cas(dir.path())?;
    assert_eq!((list.len(), active), (1, 0));
    assert!(
        remove_ca(dir.path(), 0).is_err(),
        "the last certificate is kept"
    );
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn rotation_replaces_trust_only_on_request() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let initial = generate_ca(dir.path(), false)?;
    assert_eq!(generate_ca(dir.path(), false)?, initial);
    let rotated = generate_ca(dir.path(), true)?;
    assert_ne!(fingerprint(&initial)?, fingerprint(&rotated)?);
    assert_eq!(list_cas(dir.path())?.1, 1);
    assert_eq!(prepare(dir.path(), &[]).await?.ca, rotated);
    Ok(())
}
