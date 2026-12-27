//! Verify CRX3 developer identity before preserving an unpacked extension ID.
//! This is not Web Store approval and must never grant native privileges.
//! Format: Chromium components/crx_file/crx3.proto and crx_verifier.cc.
use base64::{engine::general_purpose::STANDARD, Engine};
use prost::Message;
use rsa::{pkcs1v15, pkcs8::DecodePublicKey, RsaPublicKey};
use rsa::signature::Verifier;
use sha2::{Digest, Sha256};

const MAX_HEADER: usize = 4 * 1024 * 1024;
const MAX_PROOFS: usize = 16;

#[derive(Clone, PartialEq, Message)]
struct Header {
    #[prost(message, repeated, tag = "2")]
    rsa: Vec<Proof>,
    #[prost(message, repeated, tag = "3")]
    ecdsa: Vec<Proof>,
    #[prost(bytes = "vec", optional, tag = "10000")]
    signed: Option<Vec<u8>>,
}
#[derive(Clone, PartialEq, Message)]
struct Proof {
    #[prost(bytes = "vec", optional, tag = "1")]
    key: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "2")]
    signature: Option<Vec<u8>>,
}
#[derive(Clone, PartialEq, Message)]
struct SignedHeader {
    #[prost(bytes = "vec", optional, tag = "1")]
    id: Option<Vec<u8>>,
}

pub struct VerifiedCrx<'a> {
    pub archive: &'a [u8],
    /// The verified developer SPKI, encoded as required by Chromium's
    /// manifest key field. Never use this as a native permission grant.
    pub manifest_key: String,
    pub chromium_id: String,
}
pub fn verify(bytes: &[u8]) -> Result<VerifiedCrx<'_>, String> {
    if bytes.len() < 12 || &bytes[..4] != b"Cr24" ||
        u32::from_le_bytes(bytes[4..8].try_into().unwrap()) != 3 {
        return Err("Only CRX3 packages can preserve a signed identity".into());
    }
    let n = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    if n == 0 || n > MAX_HEADER || n >= bytes.len() - 12 {
        return Err("Invalid CRX3 header size".into());
    }
    let header = Header::decode(&bytes[12..12+n]).map_err(|_| "Malformed CRX3 header")?;
    let signed = header.signed.as_deref().ok_or("Missing CRX3 signed header")?;
    let id = SignedHeader::decode(signed).map_err(|_| "Malformed CRX3 signed header")?
        .id.filter(|v| v.len() == 16).ok_or("Missing or invalid CRX3 extension ID")?;
    let archive = &bytes[12+n..];
    if !archive.starts_with(b"PK\x03\x04") {
        return Err("CRX3 payload is not a ZIP archive".into());
    }
    if header.rsa.len() + header.ecdsa.len() > MAX_PROOFS {
        return Err("Too many CRX3 signature proofs".into());
    }
    let mut message = Vec::with_capacity(20 + signed.len() + archive.len());
    message.extend_from_slice(b"CRX3 SignedData\0");
    message.extend_from_slice(&(signed.len() as u32).to_le_bytes());
    message.extend_from_slice(signed);
    message.extend_from_slice(archive);
    let mut developer_key = None;
    for (proof, ec) in header.rsa.iter().map(|p| (p, false)).chain(header.ecdsa.iter().map(|p| (p, true))) {
        let key = proof.key.as_deref().filter(|x| !x.is_empty() && x.len() <= 2048)
            .ok_or("Missing or oversized CRX3 public key")?;
        let sig = proof.signature.as_deref().filter(|x| !x.is_empty() && x.len() <= 1024)
            .ok_or("Missing or oversized CRX3 signature")?;
        let valid = if ec {
            let public = p256::ecdsa::VerifyingKey::from_public_key_der(key)
                .map_err(|_| "Invalid CRX3 EC key")?;
            let signature = p256::ecdsa::Signature::from_der(sig)
                .map_err(|_| "Invalid CRX3 EC signature encoding")?;
            public.verify(&message, &signature).is_ok()
        } else {
            use rsa::traits::PublicKeyParts;
            let public = RsaPublicKey::from_public_key_der(key)
                .map_err(|_| "Invalid CRX3 RSA key")?;
            if !(2048..=8192).contains(&public.n().bits()) {
                return Err("Unsupported CRX3 RSA key size".into());
            }
            let signature = pkcs1v15::Signature::try_from(sig)
                .map_err(|_| "Invalid CRX3 RSA signature encoding")?;
            pkcs1v15::VerifyingKey::<Sha256>::new(public).verify(&message, &signature).is_ok()
        };
        if !valid {
            return Err("CRX3 package signature verification failed".into());
        }
        if Sha256::digest(key)[..16] == id[..] {
            if developer_key.replace(STANDARD.encode(key)).is_some() {
                return Err("Ambiguous CRX3 developer proof".into());
            }
        }
    }
    Ok(VerifiedCrx {
        archive,
        manifest_key: developer_key.ok_or("No verified CRX3 proof matches the extension ID")?,
        chromium_id: id.iter().flat_map(|b|[char::from(b'a'+(b>>4)),char::from(b'a'+(b&15))]).collect(),
    })
}

#[cfg(test)]
pub(crate) fn signed_test_crx(archive: &[u8], wrong_id: bool, ec: bool) -> (Vec<u8>, String) {
    use rsa::{pkcs8::EncodePublicKey, signature::{Signer, SignatureEncoding}};
    let (key, rsa_key, ec_key) = if ec {
        let signing = p256::ecdsa::SigningKey::random(&mut rand::thread_rng());
        let key = signing.verifying_key().to_public_key_der().unwrap().as_bytes().to_vec();
        (key, None, Some(signing))
    } else {
        let signing = rsa::RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
        let key = signing.to_public_key().to_public_key_der().unwrap().as_bytes().to_vec();
        (key, Some(signing), None)
    };
    let mut id = Sha256::digest(&key)[..16].to_vec();
    if wrong_id { id[0] ^= 1; }
    let signed = SignedHeader { id: Some(id) }.encode_to_vec();
    let mut message = b"CRX3 SignedData\0".to_vec();
    message.extend_from_slice(&(signed.len() as u32).to_le_bytes());
    message.extend_from_slice(&signed);
    message.extend_from_slice(archive);
    let signature = if let Some(signing) = ec_key {
        let sig: p256::ecdsa::Signature = signing.sign(&message);
        sig.to_der().as_bytes().to_vec()
    } else {
        pkcs1v15::SigningKey::<Sha256>::new(rsa_key.unwrap()).sign(&message).to_vec()
    };
    let proof = Proof { key: Some(key.clone()), signature: Some(signature) };
    let header = Header {
        rsa: if ec { vec![] } else { vec![proof.clone()] },
        ecdsa: if ec { vec![proof] } else { vec![] },
        signed: Some(signed),
    }.encode_to_vec();
    let mut result = b"Cr24".to_vec();
    result.extend_from_slice(&3_u32.to_le_bytes());
    result.extend_from_slice(&(header.len() as u32).to_le_bytes());
    result.extend_from_slice(&header);
    result.extend_from_slice(archive);
    (result, STANDARD.encode(key))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn genuine_identity_and_payload_binding() {
        for ec in [false, true] {
            let archive = b"PK\x03\x04 synthetic archive payload";
            let (mut file, expected) = signed_test_crx(archive, false, ec);
            let result = verify(&file).unwrap();
            assert_eq!(result.archive, archive);
            assert_eq!(result.manifest_key, expected);
            *file.last_mut().unwrap() ^= 1;
            assert!(verify(&file).is_err());
        }
    }
    #[test]
    fn rejects_valid_signature_for_wrong_id_and_truncated_headers() {
        let (file, _) = signed_test_crx(b"PK\x03\x04 data", true, true);
        assert!(verify(&file).is_err());
        assert!(verify(&file[..11]).is_err());
        assert!(verify(b"Cr24\x03\0\0\0\xff\xff\xff\x7f!").is_err());
    }
}
