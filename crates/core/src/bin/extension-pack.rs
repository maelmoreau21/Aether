//! Offline signing utility. Keys never go through the server or browser.
use aws_lc_rs::signature::{KeyPair as _, ML_DSA_65_SIGNING, PqdsaKeyPair};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use media_extension_sdk::{Manifest, Package};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "keygen" {
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| "key generation failed")?;
        write_private_key(&args[2], key.as_ref())?;
        let pair = Ed25519KeyPair::from_pkcs8(key.as_ref()).map_err(|_| "invalid key")?;
        println!("{}", STANDARD.encode(pair.public_key().as_ref()));
        return Ok(());
    }
    if args.len() == 3 && args[1] == "keygen-pq" {
        let pair =
            PqdsaKeyPair::generate(&ML_DSA_65_SIGNING).map_err(|_| "key generation failed")?;
        let document = pair.to_pkcs8v1().map_err(|_| "key generation failed")?;
        write_private_key(&args[2], document.as_ref())?;
        println!("{}", STANDARD.encode(pair.public_key().as_ref()));
        return Ok(());
    }
    if args.len() == 4 && args[1] == "public-key" {
        // The hybrid publisher key an administrator trusts: both public keys.
        let key_bytes = zeroize::Zeroizing::new(std::fs::read(&args[2])?);
        let key = Ed25519KeyPair::from_pkcs8(&key_bytes).map_err(|_| "invalid key")?;
        let ml_dsa = read_ml_dsa_key(&args[3])?;
        let hybrid = [key.public_key().as_ref(), ml_dsa.public_key().as_ref()].concat();
        println!("{}", STANDARD.encode(hybrid));
        return Ok(());
    }
    if args.len() == 4 && args[1] == "verify" {
        // Check a package exactly as the Core does before installing it, including a
        // package signed outside this tool (for example by a release workflow).
        let package: Package = serde_json::from_slice(&std::fs::read(&args[2])?)?;
        let key = STANDARD.decode(std::fs::read_to_string(&args[3])?.trim())?;
        aether_core::extensions::validate_package(&package, &key)
            .map_err(|code| format!("invalid extension package: {code}"))?;
        println!(
            "{}@{} signed by {} is valid",
            package.manifest.id, package.manifest.version, package.publisher_id
        );
        return Ok(());
    }
    if !(7..=8).contains(&args.len()) || args[1] != "pack" {
        return Err("Usage: media-extension-pack keygen KEY.pk8 | keygen-pq PQ_KEY.pk8 | public-key KEY.pk8 PQ_KEY.pk8 | pack MANIFEST.json MODULE.wasm KEY.pk8 PUBLISHER_ID OUTPUT.json [PQ_KEY.pk8] | verify PACKAGE.json PUBLIC_KEY.txt".into());
    }
    let wasm = std::fs::read(&args[3])?;
    let manifest: Manifest = serde_json::from_slice(&std::fs::read(&args[2])?)?;
    let key_bytes = zeroize::Zeroizing::new(std::fs::read(&args[4])?);
    let key = Ed25519KeyPair::from_pkcs8(&key_bytes).map_err(|_| "invalid key")?;
    let mut package = Package {
        manifest,
        publisher_id: args[5].clone(),
        wasm: STANDARD.encode(&wasm),
        sha256: hex::encode(Sha256::digest(&wasm)),
        signature: String::new(),
        ml_dsa_signature: None,
    };
    let signed = package.signing_bytes()?;
    package.signature = STANDARD.encode(key.sign(&signed).as_ref());
    let mut public_key = key.public_key().as_ref().to_vec();
    if let Some(path) = args.get(7) {
        let ml_dsa = read_ml_dsa_key(path)?;
        let mut signature = vec![0; ML_DSA_65_SIGNING.signature_len()];
        let length = ml_dsa
            .sign(&signed, &mut signature)
            .map_err(|_| "signing failed")?;
        signature.truncate(length);
        package.ml_dsa_signature = Some(STANDARD.encode(signature));
        public_key.extend_from_slice(ml_dsa.public_key().as_ref());
    }
    aether_core::extensions::validate_package(&package, &public_key)
        .map_err(|_| "invalid extension package")?;
    let output = Path::new(&args[6]);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?
        .write_all(&serde_json::to_vec_pretty(&package)?)?;
    Ok(())
}

/// Never overwrites a key, and keeps it private to its owner.
fn write_private_key(path: &str, key: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(key)
}

fn read_ml_dsa_key(path: &str) -> Result<PqdsaKeyPair, Box<dyn std::error::Error>> {
    let bytes = zeroize::Zeroizing::new(std::fs::read(path)?);
    Ok(PqdsaKeyPair::from_pkcs8(&ML_DSA_65_SIGNING, &bytes).map_err(|_| "invalid ML-DSA key")?)
}
