# Build and sign firmware

[Overview](../README.md) / [First flash](flashing.md) / [USB updates](upgrade.md)

## Prepare the toolchain

Run the examples from the repository root in Bash on Linux or Git Bash on Windows. Install Git, [uv](https://docs.astral.sh/uv/), stable Rust through rustup and an OpenSSH client. Install Node.js 22+ for WebHID tests. Use the MSVC Rust toolchain with Visual Studio C++ Build Tools and a Windows SDK on Windows. On Linux, install a native C compiler, linker and the development headers required by your distribution for HID access.

~~~bash
uv run scripts/setup.py
uv run scripts/test.py
~~~

uv manages the Python environment from [pyproject.toml](../pyproject.toml) and creates a local `uv.lock` on first use. [Setup](../scripts/setup.py) adds the Cortex-M target and LLVM tools and installs cargo-binutils if needed.

Cargo fetches [Google OpenSK](https://github.com/google/OpenSK) directly on the first build or test run. The [firmware](../Cargo.toml) and [simulator](../tests/sim/Cargo.toml) pin the same Git commit. Cargo caches the checkout and its upstream submodules outside the source tree by default. Initial setup and the first build require network access. To prepare both Rust dependency sets for offline use, run the following commands while connected.

~~~bash
cargo fetch --locked
cargo fetch --locked --manifest-path tests/sim/Cargo.toml
~~~

Cargo recursively checks out upstream submodules, including Wasefire and its dependencies. The first download can be large even though the firmware does not build Wasefire. On Windows, if Git reports `path too long`, enable long paths in your user Git configuration with `git config --global core.longpaths true` and retry the fetch. This setting applies to all repositories for that user.

When updating OpenSK, set both `rev` entries to the same full commit ID, repeat the fetch commands without `--locked` and review both lockfile changes. Run `uv run scripts/test.py` before committing the manifests and lockfiles together.

The build script uses the Cargo `application` profile for both application slots. It optimizes elliptic curve arithmetic for speed while limiting overall image size. Stage0 uses the size-optimized `release` profile. BOOT uses the `boot` profile with speed optimizations for P-384 arithmetic and SHA-384. A manual `cargo build --release` of the application will use different optimization settings.

## Choose a signing identity

Use a dedicated **ECDSA P-384** identity. Release builds request signatures exclusively through the SSH agent. They never load a private key file. For existing devices use the identity matching the bootloader's embedded public key. Generating a new identity cannot authorize updates for those devices.

### Use an existing agent identity

Enable your SSH agent, unlock it and list the available public keys. If using Bitwarden, enable its desktop SSH agent and select the vault identity intended for firmware signing.

~~~bash
ssh-add -L
ssh-add -l
~~~

Use `--key-name` to select the full comment after the key type and Base64 data in `ssh-add -L`. Quote comments containing spaces. No local public key file is required.

~~~bash
uv run scripts/build.py --key-name "NrfKey firmware signing" --compile-only
uv run scripts/build.py --key-name "NrfKey firmware signing"
~~~

Matching is exact and case-sensitive. Empty, missing or duplicate names are rejected. Compare the printed SHA-256 fingerprint with a trusted record before deploying or signing. The build pins the selected public key across compilation and signing. A compile-only build queries the agent without requesting a signature.

Alternatively, save one matching `ecdsa-sha2-nistp384` line directly to `keys/dev.pub`. Choose either `--key-name` or `--public-key`. When neither option is set, the build reads `keys/dev.pub`.

~~~bash
ssh-keygen -lf keys/dev.pub
~~~

### Generate a new identity with ssh-keygen

Use this option only for a new trust root. Run the following commands from the repository root and choose a strong passphrase when prompted. The example stops if either key file already exists.

~~~bash
(
  set -eu
  umask 077
  mkdir -p keys
  if [[ -e keys/dev || -e keys/dev.pub ]]; then
    echo "Check existing keys/dev and keys/dev.pub before generating a new identity." >&2
    exit 1
  fi
  ssh-keygen -t ecdsa -b 384 -f keys/dev -C "NrfKey firmware signing"
  ssh-keygen -lf keys/dev.pub
)
~~~

Keep the private key `keys/dev` confidential and back it up securely. The OpenSSH public key `keys/dev.pub` is ready for builds. Both files are ignored by Git.

Import `keys/dev` into your signing agent using its supported import workflow. For a running OpenSSH agent, load the key and compare its fingerprint with the one printed above.

~~~bash
ssh-add keys/dev
ssh-add -l
~~~

See [key management](security.md) before deploying the new identity.

## Compile without signing

~~~bash
uv run scripts/build.py --compile-only --public-key keys/dev.pub
~~~

This step requires only the public key. The build embeds the same release key in the bootloader and both applications, then checks all three binaries. The applications use different link addresses. Unsigned ELF and BIN files are written to `target/firmware/`. The default public key path is `keys/dev.pub`. Use `--public-key` to select a different P-384 public PEM or OpenSSH public key. The build emits a single OpenSSH public key line without the original comment. Only the firmware embeds the binary point.

## Sign a release

Edit the following fields in [Cargo.toml](../Cargo.toml).

```toml
[package]
version = "0.2.0"

[package.metadata.firmware]
boot-version = 2
app-version = 2
security-version = 1
```

Use a positive major.minor.patch release (8, 8 and 16 bits). Increment the release for every publication. Refresh the root package entry in Cargo.lock after changing the package version, for example with `cargo update -p nrfkey --offline`, and review the diff before building with `--locked`.

Each component counter and the security floor are positive 32-bit integers. Advance the counter of every component that needs installation, including changes in shared code. Keep the security level unless an update must permanently raise the floor. The console compares counters, so every device with the same component counter must have equivalent functionality. Changes to release metadata alone are committed through an APP trial.

~~~bash
uv run scripts/build.py --key-name "NrfKey firmware signing"
~~~

Review the SSH fingerprint before approving the single [signed manifest](architecture.md#shared-release-manifest). Keep the original ZIP for interrupted installations. The build refuses to overwrite a published version. Intermediate ELF, raw binaries and the public key remain under `target/firmware/`.

| Artifact | Intended use |
| --- | --- |
| `dist/nrfkey-<version>.zip` | WebHID update of BOOT and APP |
| `dist/nrfkey-<version>-factory.bin` | Initial SWD provisioning including stage 0, BOOT, initial state and slot A |

## Agent troubleshooting

- On Linux, ensure `SSH_AUTH_SOCK` points to the intended agent in the shell running uv.
- On Windows, native Python uses Paramiko's Windows agent discovery. Check for competing Pageant or OpenSSH agents. A Git Bash-only socket may expose a different set of identities. Compare the keys listed by the native Windows OpenSSH client.
- If no identity matches, check the selected public key, agent availability and vault lock state. Never provide a private key to `--public-key`.
- If a request is denied, check the agent prompt and retry the build after resolving the cause. There is no file-based signing fallback.

## Clean build outputs

Run `cargo clean --target-dir target` to remove compiled files and test fixtures. Keep public trust records, private key backups and signed releases separate from disposable build outputs.
