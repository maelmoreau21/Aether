use super::*;
use aws_lc_rs::signature::{ML_DSA_65, UnparsedPublicKey as MlDsaPublicKey};
use base64::engine::general_purpose::STANDARD;
use media_extension_sdk::{API_VERSION, MAX_MODULE, Package};
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};

const ED25519_KEY: usize = 32;
pub(super) const ML_DSA_KEY: usize = 1952;
const HYBRID_KEY: usize = ED25519_KEY + ML_DSA_KEY;

/// A publisher key is an Ed25519 key, alone or followed by an ML-DSA-65 key.
pub(super) fn is_publisher_key(key: &[u8]) -> bool {
    matches!(key.len(), ED25519_KEY | HYBRID_KEY)
}

/// Whether `new` is the hybrid form of the Ed25519 key `trusted`: a publisher
/// adding its post-quantum key, which the trusted classical key vouches for.
pub(super) fn strengthens(trusted: &[u8], new: &[u8]) -> bool {
    trusted.len() == ED25519_KEY && new.len() == HYBRID_KEY && new.starts_with(trusted)
}

/// The Ed25519 half of a publisher key.
pub(super) fn classical_key(key: &[u8]) -> &[u8] {
    &key[..key.len().min(ED25519_KEY)]
}

/// With a hybrid key both signatures must verify; with an Ed25519 key only the
/// classical one is checked.
pub fn validate_package(package: &Package, public_key: &[u8]) -> Result<(), &'static str> {
    let m = &package.manifest;
    if m.api_version != API_VERSION {
        return Err("incompatible_api");
    }
    if !identifier(&m.id)
        || !identifier(&package.publisher_id)
        || m.name.is_empty()
        || m.name.len() > 120
        || m.description.len() > 2048
        || m.author.is_empty()
        || m.author.len() > 120
        || m.license.is_empty()
        || m.license.len() > 80
        || m.repository.len() > 512
        || !m.repository.starts_with("https://")
        || m.version.split('.').count() != 3
        || m.version
            .split('.')
            .any(|s| s.is_empty() || s.len() > 8 || !s.bytes().all(|b| b.is_ascii_digit()))
        || m.permissions.is_empty()
        || m.http_hosts.len() > 16
        || m.http_hosts.iter().any(|host| !http_host(host))
        || m.permissions
            .iter()
            .any(|p| !super::permissions::is_allowed(p))
    {
        return Err("invalid_manifest");
    }
    if package.wasm.len() > MAX_MODULE * 4 / 3 + 4 {
        return Err("module_too_large");
    }
    if let Some(migration) = &m.storage_migration {
        let valid_key = |key: &str| !key.is_empty() && key.len() <= 256;
        if migration.from_version.len() > 32
            || migration.key_renames.len() > 32
            || migration
                .key_renames
                .iter()
                .enumerate()
                .any(|(index, rename)| {
                    !valid_key(&rename.from)
                        || !valid_key(&rename.to)
                        || rename.from == rename.to
                        || migration
                            .key_renames
                            .iter()
                            .any(|other| other.from == rename.to)
                        || migration.key_renames[..index]
                            .iter()
                            .any(|other| other.from == rename.from || other.to == rename.to)
                })
        {
            return Err("invalid_storage_migration");
        }
    }
    let wasm = STANDARD
        .decode(&package.wasm)
        .map_err(|_| "invalid_module")?;
    if wasm.len() > MAX_MODULE || !wasm.starts_with(b"\0asm") {
        return Err("invalid_module");
    }
    // A module over the 1.0 limit only runs on hosts of ABI 1.1, which its package must declare
    // so that older Cores never offer it.
    if wasm.len() > media_extension_sdk::MAX_MODULE_V1_0
        && !super::repositories::accepts_large_input(m.target_abi.as_deref())
    {
        return Err("module_too_large");
    }
    if package.sha256 != hex::encode(Sha256::digest(&wasm)) {
        return Err("invalid_digest");
    }
    let signature = STANDARD
        .decode(&package.signature)
        .map_err(|_| "invalid_signature")?;
    let signed = package.signing_bytes().map_err(|_| "invalid_manifest")?;
    if !is_publisher_key(public_key) {
        return Err("invalid_signature");
    }
    UnparsedPublicKey::new(&ED25519, classical_key(public_key))
        .verify(&signed, &signature)
        .map_err(|_| "invalid_signature")?;
    let ml_dsa_key = &public_key[ED25519_KEY..];
    if ml_dsa_key.is_empty() {
        return Ok(());
    }
    let signature = package
        .ml_dsa_signature
        .as_deref()
        .and_then(|signature| STANDARD.decode(signature).ok())
        .ok_or("invalid_signature")?;
    MlDsaPublicKey::new(&ML_DSA_65, ml_dsa_key)
        .verify(&signed, &signature)
        .map_err(|_| "invalid_signature")
}

// Validate the same bounded module envelope used by the worker before any
// prospective version switch; signature and digest have already been checked.
pub(super) fn validate_update_module(package: &Package) -> Result<(), &'static str> {
    use wasmi::{Config, EnforcedLimits, Engine, FuncType, Module, ValType};
    let bytes = STANDARD
        .decode(&package.wasm)
        .map_err(|_| "invalid_module")?;
    let mut config = Config::default();
    config.consume_fuel(true).allow_start_fn(false);
    config.enforced_limits(EnforcedLimits::strict());
    config.set_max_stack_height(64 * 1024);
    config.set_max_recursion_depth(128);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, &bytes).map_err(|_| "invalid_module")?;
    let host_signature = FuncType::new([ValType::I32, ValType::I32], [ValType::I64]);
    for import in module.imports() {
        let allowed = import.module() == "aether" && import.name() == "aether_host_http"
            || import.module() == "media"
                && matches!(
                    import.name(),
                    "media_host_storage_v1" | "media_host_objects_v1"
                );
        if !allowed || import.ty().func() != Some(&host_signature) {
            return Err("imports_forbidden");
        }
    }
    let alloc = FuncType::new([ValType::I32], [ValType::I32]);
    let run = FuncType::new([ValType::I32, ValType::I32], [ValType::I64]);
    if module
        .get_export("media_alloc")
        .and_then(|e| e.func().cloned())
        != Some(alloc)
        || module
            .get_export("media_run")
            .and_then(|e| e.func().cloned())
            != Some(run)
        || !module
            .get_export("memory")
            .and_then(|e| e.memory().copied())
            .is_some_and(|m| !m.is_64() && m.minimum() <= 256)
    {
        return Err("incompatible_abi");
    }
    Ok(())
}
