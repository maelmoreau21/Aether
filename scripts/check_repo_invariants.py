#!/usr/bin/env python3
"""Executable enforcement of Aether's architectural, security, and crypto invariants.

Replaces prose rules in AGENTS.md / docs/SECURITY.md / ARCHITECTURE.md with fast,
deterministic static checks suitable for local runs and CI.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11 fallback
    tomllib = None  # type: ignore[assignment]

ROOT = Path(__file__).resolve().parent.parent

BANNED_CLASSICAL_CRYPTO_CRATES = (
    "x25519-dalek",
    "ed25519-dalek",
    "rsa",
    "p256",
    "p384",
    "k256",
    "openssl",
    "native-tls",
)

WORKSPACE_CRATE_NAMES = (
    "aether-core",
    "media-node",
    "media-contracts",
    "media-extension-sdk",
    "aether-client",
    "aether-client-ffi",
)

PRIVATE_KEY_HEADER = re.compile(
    r"-----BEGIN (?:RSA |EC |OPENSSH |DSA )?PRIVATE KEY-----"
)
ROLE_ENUM_RE = re.compile(r"pub\s+enum\s+Role\s*\{([^}]*)\}", re.S)
WRITE_OP_RE = re.compile(
    r"\.write\(\s*true\s*\)|\.create\(\s*true\s*\)|\.truncate\(\s*true\s*\)|"
    r"fs::write\b|remove_file\b|remove_dir_all\b"
)


def _load_toml(path: Path) -> dict:
    text = path.read_text(encoding="utf-8")
    if tomllib is not None:
        return tomllib.loads(text)
    result: dict = {}
    current_section: dict | None = None
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            sec = line[1:-1].strip()
            if sec in ("dependencies", "dev-dependencies", "build-dependencies"):
                current_section = result.setdefault(sec, {})
            elif sec.startswith("target.") and sec.endswith(("dependencies",)):
                parts = sec.rsplit(".", 1)
                current_section = result.setdefault("target", {}).setdefault(parts[0], {}).setdefault(parts[1], {})
            else:
                current_section = None
        elif current_section is not None and "=" in line:
            k, v = line.split("=", 1)
            k = k.strip().strip('"').strip("'")
            v = v.strip()
            if "features" in v:
                m = re.search(r"features\s*=\s*\[([^\]]*)\]", v)
                feats = [x.strip().strip('"').strip("'") for x in m.group(1).split(",") if x.strip()] if m else []
                current_section[k] = {"features": feats}
            else:
                current_section[k] = v
    return result


def _all_deps(manifest: dict) -> dict:
    deps: dict = {}
    for key in ("dependencies", "dev-dependencies", "build-dependencies"):
        deps.update(manifest.get(key, {}))
    for target_cfg in manifest.get("target", {}).values():
        for key in ("dependencies", "dev-dependencies", "build-dependencies"):
            deps.update(target_cfg.get(key, {}))
    return deps


def check_crate_boundaries(root: Path) -> list[str]:
    errors: list[str] = []
    node_toml = root / "crates/node/Cargo.toml"
    if node_toml.is_file():
        node_deps = _all_deps(_load_toml(node_toml))
        for forbidden in ("aether-core", "sqlx"):
            if forbidden in node_deps:
                errors.append(f"crates/node/Cargo.toml must not depend on {forbidden}")

    shared_toml = root / "crates/shared/Cargo.toml"
    if shared_toml.is_file():
        shared_deps = _all_deps(_load_toml(shared_toml))
        for sibling in WORKSPACE_CRATE_NAMES:
            if sibling in shared_deps:
                errors.append(
                    f"crates/shared/Cargo.toml must not depend on workspace crate {sibling}"
                )
    return errors


def check_post_quantum_crypto(root: Path) -> list[str]:
    errors: list[str] = []
    for manifest_path in sorted(root.glob("crates/*/Cargo.toml")) + sorted(
        root.glob("apps/*/Cargo.toml")
    ):
        rel = manifest_path.relative_to(root).as_posix()
        deps = _all_deps(_load_toml(manifest_path))
        for banned in BANNED_CLASSICAL_CRYPTO_CRATES:
            if banned in deps:
                errors.append(
                    f"{rel}: banned pure-classical/legacy crypto crate '{banned}' "
                    "(use aws-lc-rs hybrid ML-KEM / ML-DSA)"
                )
        for tls_crate in ("rustls", "tokio-rustls"):
            if tls_crate in deps and isinstance(deps[tls_crate], dict):
                features = set(deps[tls_crate].get("features", []))
                if "aws_lc_rs" not in features and "aws-lc-rs" not in features:
                    errors.append(
                        f"{rel}: {tls_crate} must enable 'aws_lc_rs' for hybrid X25519MLKEM768"
                    )
    return errors


def check_roles_enum(root: Path) -> list[str]:
    identity_rs = root / "crates/core/src/identity.rs"
    if not identity_rs.is_file():
        return ["crates/core/src/identity.rs missing"]
    text = identity_rs.read_text(encoding="utf-8")
    m = ROLE_ENUM_RE.search(text)
    if not m:
        return ["pub enum Role not found in crates/core/src/identity.rs"]
    variants = [
        line.strip().rstrip(",").split("(")[0].split("{")[0].strip()
        for line in m.group(1).splitlines()
        if line.strip() and not line.strip().startswith(("//", "#["))
    ]
    if set(variants) != {"Administrator", "User"}:
        return [
            f"Role enum must contain only Administrator and User, found: {variants}"
        ]
    return []


def check_node_media_readonly(root: Path) -> list[str]:
    files_rs = root / "crates/node/src/files.rs"
    if not files_rs.is_file():
        return ["crates/node/src/files.rs missing"]
    text = files_rs.read_text(encoding="utf-8")
    prod_part = text.split("#[cfg(test)]", 1)[0]
    if WRITE_OP_RE.search(prod_part):
        return [
            "crates/node/src/files.rs production code must not perform write/delete operations"
        ]
    return []


def check_no_private_keys(root: Path) -> list[str]:
    errors: list[str] = []
    try:
        tracked = subprocess.check_output(
            ["git", "ls-files"], cwd=root, text=True, stderr=subprocess.DEVNULL
        ).splitlines()
    except (subprocess.CalledProcessError, FileNotFoundError):
        tracked = [
            p.relative_to(root).as_posix()
            for p in root.rglob("*")
            if p.is_file() and ".git" not in p.parts
        ]
    for rel in tracked:
        if rel.startswith("crates/core/tests/fixtures/") or rel == "scripts/check_repo_invariants.py":
            continue
        p = root / rel
        if not p.is_file() or p.suffix in {".png", ".jpg", ".webp", ".mp4", ".mkv", ".wasm", ".ico"}:
            continue
        try:
            content = p.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        if PRIVATE_KEY_HEADER.search(content):
            errors.append(f"{rel}: contains private key PEM header")
    return errors


def check_agents_md_size(root: Path, max_bytes: int = 512) -> list[str]:
    agents = root / "AGENTS.md"
    if not agents.is_file():
        return ["AGENTS.md missing"]
    size = agents.stat().st_size
    if size > max_bytes:
        return [f"AGENTS.md exceeds {max_bytes} byte budget ({size} bytes)"]
    return []


def check_all(root: Path) -> list[str]:
    errors: list[str] = []
    errors.extend(check_crate_boundaries(root))
    errors.extend(check_post_quantum_crypto(root))
    errors.extend(check_roles_enum(root))
    errors.extend(check_node_media_readonly(root))
    errors.extend(check_no_private_keys(root))
    errors.extend(check_agents_md_size(root))
    return errors


def main() -> int:
    errors = check_all(ROOT)
    if errors:
        print("Repository invariant violations:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1
    print("OK: all repository invariants passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
