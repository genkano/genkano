//! Le certificat qui chiffre la connexion hors de cette machine.

use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::net::IpAddr;
use std::path::Path;

use rcgen::{CertificateParams, DnType, KeyPair};
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use sha2::{Digest, Sha256};

use crate::store::private_file;

/// Un certificat et sa clé, au format PEM.
pub struct Certificate {
    /// La chaîne de certificats.
    pub chain: Vec<u8>,
    /// La clé privée.
    pub key: Vec<u8>,
}

/// Le certificat propre à cette maison, créé une seule fois dans `path`.
///
/// Aucune autorité ne le connaît : chaque navigateur demande une première
/// confirmation. L'empreinte rendue permet de vérifier que c'est le bon.
pub fn own_certificate(path: &Path, address: IpAddr) -> Result<(Certificate, String), Box<dyn Error>> {
    if !path.exists() {
        let mut names = vec!["rusty-home.local".to_owned(), "localhost".to_owned()];
        if !address.is_unspecified() {
            names.push(address.to_string());
        }
        let mut params = CertificateParams::new(names)?;
        params.distinguished_name.push(DnType::CommonName, "Rusty Home");
        let key = KeyPair::generate()?;
        let chain = params.self_signed(&key)?.pem();
        // Écrit à côté puis renommé : une coupure ne laisse pas un fichier incomplet.
        let draft = path.with_extension("tmp");
        fs::remove_file(&draft).or_else(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        })?;
        let mut file = private_file(&draft)?;
        file.write_all(chain.as_bytes())?;
        file.write_all(key.serialize_pem().as_bytes())?;
        file.sync_all()?;
        fs::rename(&draft, path)?;
    }
    let pem = fs::read(path)?;
    let print = fingerprint(&pem)?;
    Ok((Certificate { chain: pem.clone(), key: pem }, print))
}

/// L'empreinte SHA-256, écrite comme dans les navigateurs.
fn fingerprint(pem: &[u8]) -> Result<String, Box<dyn Error>> {
    let certificate = CertificateDer::from_pem_slice(pem).map_err(|error| format!("certificat illisible : {error}"))?;
    let mut text = String::new();
    for byte in Sha256::digest(&certificate) {
        let separator = if text.is_empty() { "" } else { ":" };
        write!(text, "{separator}{byte:02X}")?;
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_certificate_is_created_once() {
        let path = std::env::temp_dir().join(format!("rusty-home-{}-cert.pem", std::process::id()));
        let address = IpAddr::from([192, 168, 1, 20]);
        let (first, print) = own_certificate(&path, address).unwrap();
        let (second, same) = own_certificate(&path, address).unwrap();
        assert_eq!(first.chain, second.chain);
        assert_eq!(print, same);
        assert_eq!(print.len(), 32 * 3 - 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        fs::remove_file(path).unwrap();
    }
}
