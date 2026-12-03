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

fn read_ca(dir: &Path) -> Result<Option<Authority>> {
    match fs::read(dir.join("authority.json")) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write_ca(dir: &Path, replace: bool) -> Result<Authority> {
    let key = KeyPair::generate()?;
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, "EMWebShare local CA");
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    let pair = (params.self_signed(&key)?.pem(), key.serialize_pem());
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&serde_json::to_vec(&pair)?)?;
    file.as_file().sync_all()?;
    let path = dir.join("authority.json");
    if replace {
        file.persist(path)?;
    } else if let Err(error) = file.persist_noclobber(path) {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            if let Some(existing) = read_ca(dir)? {
                return Ok(existing);
            }
        }
        return Err(error.into());
    }
    Ok(pair)
}

pub fn public_ca(dir: &Path) -> Result<Option<String>> {
    Ok(read_ca(dir)?.map(|(certificate, _)| certificate))
}

pub fn generate_ca(dir: &Path, replace: bool) -> Result<String> {
    Ok(write_ca(dir, replace)?.0)
}

/// Everything a listener needs for TLS: the rustls config for TCP, the same
/// certificate and key in the form QUIC expects, and the public CA in PEM form.
pub struct Identity {
    pub tls: RustlsConfig,
    pub chain: Vec<rustls::pki_types::CertificateDer<'static>>,
    pub key: rustls::pki_types::PrivateKeyDer<'static>,
    pub ca: String,
}

impl Clone for Identity {
    fn clone(&self) -> Self {
        Self {
            tls: self.tls.clone(),
            chain: self.chain.clone(),
            key: self.key.clone_key(),
            ca: self.ca.clone(),
        }
    }
}

pub async fn prepare(dir: &Path, addresses: &[IpAddr]) -> Result<Identity> {
    fs::create_dir_all(dir)?;
    let (pem, key) = match read_ca(dir)? {
        Some(pair) => pair,
        None => write_ca(dir, false)?,
    };
    let root_key = KeyPair::from_pem(&key)?;
    let issuer = CertificateParams::from_ca_cert_pem(&pem)?.self_signed(&root_key)?;
    let leaf_key = KeyPair::generate()?;
    let mut names = vec!["localhost".to_owned(), "127.0.0.1".to_owned()];
    names.extend(addresses.iter().map(ToString::to_string));
    names.sort();
    names.dedup();
    let params = CertificateParams::new(names)?;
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

#[cfg(test)]
#[tokio::test]
async fn rotation_replaces_trust_only_on_request() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let initial = generate_ca(dir.path(), false)?;
    assert_eq!(generate_ca(dir.path(), false)?, initial);
    let rotated = generate_ca(dir.path(), true)?;
    assert_ne!(fingerprint(&initial)?, fingerprint(&rotated)?);
    assert_eq!(public_ca(dir.path())?, Some(rotated.clone()));
    assert_eq!(prepare(dir.path(), &[]).await?.ca, rotated);
    Ok(())
}
