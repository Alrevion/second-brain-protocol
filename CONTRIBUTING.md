# Contributing to SBP (Second Brain Protocol)

Thank you for helping improve **SBP — Second Brain Protocol** (CLI: `sb`).

## Local checks

Run the same gates CI enforces before opening a pull request:

```bash
cargo fmt --manifest-path rust/Cargo.toml --check
cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path rust/Cargo.toml
cargo build --release --manifest-path rust/Cargo.toml
./rust/target/release/sb gen-docs . --check
```

## Editing schemas and docs

- Machine contracts live under `schemas/` (`envelope.schema.json`, `type-registry.json`, `plugin.schema.json`).
- After changing a schema, regenerate the tables in `docs/ENVELOPE.md`:

  ```bash
  ./rust/target/release/sb gen-docs .
  ```

- CI fails if `docs/ENVELOPE.md` drifts from `schemas/`.

## Adding domain cards or plugins

- Follow `docs/PLUGIN-SPEC.md` and copy `templates/domain-card.md` into `plugins/domains/<name>/card.md`.
- Validate manifests and frontmatter with `./rust/target/release/sb check .`.
- Do not change core epistemic invariants (`verified` reserved for `protocol`, `staging/` never indexed, `local: true` never sent to cloud embeddings) without an explicit proposal describing the threat model impact.

## Code style

- Keep the runtime pure Rust and dependency-light.
- Avoid introducing external interpreter dependencies inside `rust/src/`.
- Format with `cargo fmt` and keep `cargo clippy --all-targets -- -D warnings` clean.
