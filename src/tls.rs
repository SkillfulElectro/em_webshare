use anyhow::Result;
use axum_server::tls_rustls::RustlsConfig;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use std::{fs, io::Write, net::IpAddr, path::Path};

pub async fn prepare(dir: &Path, ip: IpAddr) -> Result<(RustlsConfig, String)> {
    fs::create_dir_all(dir)?;
    let root_path = dir.join("authority.json");
    let (pem, key): (String, String) = match fs::read(&root_path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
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
            file.persist_noclobber(root_path)?;
            pair
        }
        Err(e) => return Err(e.into()),
    };
    let root_key = KeyPair::from_pem(&key)?;
    let issuer = CertificateParams::from_ca_cert_pem(&pem)?.self_signed(&root_key)?;
    let leaf_key = KeyPair::generate()?;
    let params =
        CertificateParams::new(vec![ip.to_string(), "localhost".into(), "127.0.0.1".into()])?;
    let leaf = params.signed_by(&leaf_key, &issuer, &root_key)?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = RustlsConfig::from_pem(
        (leaf.pem() + &pem).into_bytes(),
        leaf_key.serialize_pem().into_bytes(),
    )
    .await?;
    Ok((config, pem))
}
