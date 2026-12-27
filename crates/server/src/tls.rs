//! The server's self-made certificate. Clients pin its fingerprint, which travels in join links.

use std::{fs, io::Write, path::Path, sync::Arc};

use anyhow::{Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use sha2::{Digest, Sha256};

pub struct Identity {
    pub config: Arc<rustls::ServerConfig>,
    pub fingerprint: [u8; 32],
}

/// Loads the certificate from `dir`, creating it on first start.
///
/// Losing these files means every client has to join again with a new link, so they are never
/// overwritten: if only one of the two exists, that is an error rather than a reason to start over.
pub fn load_or_create(dir: &Path) -> Result<Identity> {
    let (cert_path, key_path) = (dir.join("cert.pem"), dir.join("key.pem"));
    if !cert_path.exists() && !key_path.exists() {
        create(&cert_path, &key_path).context("creating the server certificate")?;
    }
    let cert = CertificateDer::from_pem_file(&cert_path)
        .with_context(|| format!("reading {}", cert_path.display()))?;
    let key =
        PrivateKeyDer::from_pem_file(&key_path).with_context(|| format!("reading {}", key_path.display()))?;
    let fingerprint = Sha256::digest(&cert).into();

    #[expect(
        deprecated,
        reason = "ring builds everywhere without extra tools; post-quantum isn't needed here"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .context("cert.pem and key.pem don't belong together")?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Identity { config: Arc::new(config), fingerprint })
}

fn create(cert_path: &Path, key_path: &Path) -> Result<()> {
    let mut params = rcgen::CertificateParams::new(vec!["juicebox.local".into()])?;
    params.not_before = rcgen::date_time_ymd(2020, 1, 1);
    // Trust comes from the pinned fingerprint. An expiry would only cause a surprise outage.
    params.not_after = rcgen::date_time_ymd(2120, 1, 1);
    let key = rcgen::KeyPair::generate()?;
    let cert = params.self_signed(&key)?;
    write_private(key_path, key.serialize_pem().as_bytes())?;
    fs::write(cert_path, cert.pem())?;
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_survives_restarts_and_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let first = load_or_create(dir.path()).unwrap().fingerprint;
        assert_eq!(first, load_or_create(dir.path()).unwrap().fingerprint);
        fs::remove_file(dir.path().join("key.pem")).unwrap();
        assert!(load_or_create(dir.path()).is_err());
    }
}
