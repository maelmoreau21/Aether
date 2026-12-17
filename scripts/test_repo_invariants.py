"""Unit tests for scripts/check_repo_invariants.py."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from check_repo_invariants import (
    check_crate_boundaries,
    check_node_media_readonly,
    check_no_private_keys,
    check_post_quantum_crypto,
    check_roles_enum,
)


class RepoInvariantTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def write(self, rel: str, content: str) -> None:
        p = self.root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")

    def test_node_cannot_depend_on_core_or_sqlx(self) -> None:
        self.write("crates/node/Cargo.toml", '[package]\nname = "media-node"\n[dependencies]\nsqlx = "0.9"\n')
        self.write("crates/shared/Cargo.toml", '[package]\nname = "media-contracts"\n[dependencies]\n')
        errors = check_crate_boundaries(self.root)
        self.assertTrue(any("sqlx" in e for e in errors))

    def test_shared_cannot_depend_on_workspace_crates(self) -> None:
        self.write("crates/node/Cargo.toml", '[package]\nname = "media-node"\n[dependencies]\n')
        self.write("crates/shared/Cargo.toml", '[package]\nname = "media-contracts"\n[dependencies]\naether-core = { path = "../core" }\n')
        errors = check_crate_boundaries(self.root)
        self.assertTrue(any("aether-core" in e for e in errors))

    def test_banned_classical_crypto_rejected(self) -> None:
        self.write("crates/core/Cargo.toml", '[package]\nname = "aether-core"\n[dependencies]\ned25519-dalek = "2"\n')
        errors = check_post_quantum_crypto(self.root)
        self.assertTrue(any("ed25519-dalek" in e for e in errors))

    def test_rustls_without_aws_lc_rs_rejected(self) -> None:
        self.write("crates/node/Cargo.toml", '[package]\nname = "media-node"\n[dependencies]\nrustls = { version = "0.23", features = ["ring"] }\n')
        errors = check_post_quantum_crypto(self.root)
        self.assertTrue(any("aws_lc_rs" in e for e in errors))

    def test_role_enum_rejects_guest(self) -> None:
        self.write("crates/core/src/identity.rs", "pub enum Role {\n    Administrator,\n    User,\n    Guest,\n}\n")
        errors = check_roles_enum(self.root)
        self.assertTrue(any("Guest" in e for e in errors))

    def test_node_files_rejects_write_outside_tests(self) -> None:
        self.write("crates/node/src/files.rs", "fn open() { OpenOptions::new().write(true); }\n#[cfg(test)]\nmod tests {}\n")
        errors = check_node_media_readonly(self.root)
        self.assertEqual(len(errors), 1)

    def test_private_key_header_rejected(self) -> None:
        pem_header = "-----BEGIN " + "PRIVATE KEY-----"
        self.write("crates/core/src/leak.rs", f'const K: &str = "{pem_header}";\n')
        errors = check_no_private_keys(self.root)
        self.assertEqual(len(errors), 1)


if __name__ == "__main__":
    unittest.main()
