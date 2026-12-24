# NRFKey

NRFKey is USB FIDO2 security key firmware for the Nordic nRF52840. It integrates [Google OpenSK](https://github.com/google/OpenSK) with [Embassy](https://embassy.dev/) and uses a capacitive touch electrode and a single RGB LED for user interaction. See the [wiring guide](docs/hardware.md) before flashing.

- Authenticate over USB HID with ES256 and ES384 support.
- Store credentials in encrypted on-device flash.
- Install signed application updates over USB. The bootloader runs the new image directly from the inactive slot and restores the confirmed image if the trial fails.

> **Security notice**
>
> This is experimental firmware. Do not rely on it as your only way to access an account. Review the [security model](docs/security.md) before enrolling credentials or disabling debug access.

## Quick start

Run these commands from the repository root in Bash on Linux or Git Bash on Windows. If you already have a compatible device and a signed bundle, skip to [Update over USB](#update-over-usb).

### Set up the build environment

Install the [prerequisites](docs/build.md#prepare-the-toolchain) and prepare the Rust toolchain. Cargo fetches the pinned Google OpenSK revision on the first build or test run. The optional tests need no hardware or signing key.

~~~bash
uv run scripts/setup.py
uv run scripts/test.py  # Optional checks
~~~

### Build and sign

Unlock your [P-384 SSH agent identity](docs/build.md#choose-a-signing-identity). Replace `NRFKey firmware signing` with its exact comment from `ssh-add -L`. One signing request covers both application slots.

~~~bash
ssh-add -L
uv run scripts/build.py --key-name "NRFKey firmware signing" --version 1 --security 1
~~~

For an unsigned build only, use `uv run scripts/build.py --compile-only --public-key keys/dev.pub`.

### Install on a blank board

**Use the factory image only for first provisioning.** Reflashing can destroy credentials. Check [3.3 V compatibility and wiring](docs/hardware.md), install probe-rs and connect one SWD probe.

~~~bash
probe-rs download --chip nRF52840_xxAA --binary-format bin --base-address 0 \
  --verify dist/release-1-1/factory.bin &&
  probe-rs reset --chip nRF52840_xxAA
~~~

Connect the board's native USB port and check that slot A is active. On Windows, use an elevated terminal if access is denied. On Linux, grant your user access to both [HID interfaces](docs/flashing.md#3-verify-usb-enumeration).

~~~bash
uv run tools/device.py status
~~~

### Update over USB

For example, build release 2 with the same signing identity and security level. Skip this command if you already have a signed bundle.

~~~bash
uv run scripts/build.py --key-name "NRFKey firmware signing" --version 2 --security 1
~~~

Connect one key and pass only the signed bundle. The CLI reads the release public key from the device and displays its SSH fingerprint. On Windows, the management CLI may require an elevated terminal.

For a reinstall or a lower release number, review both version numbers and type `y` to proceed. Enter cancels by default.

Keep your finger off the sensor until purple flashes. Hold while purple is solid (about 5 seconds). **Release when the LED turns green or the CLI prints `Release now`.** Keep the key connected until the update finishes.

~~~bash
uv run tools/device.py update dist/release-2-1/release-2-1.ab
uv run tools/device.py status
~~~

The same command can reinstall the current release. Check that the active slot changed and the expected version is running. See [USB updates and recovery](docs/upgrade.md) for compatibility and rollback rules.

## Use a device

| Goal | Start here |
| --- | --- |
| Assemble a board or interpret the LED | [Hardware and controls](docs/hardware.md) |
| Configure SSH agent signing and build a release | [Build and sign](docs/build.md) |
| Provision a blank board with an SWD probe | [First flash and troubleshooting](docs/flashing.md) |
| Update an existing key without replacing its bootloader | [USB updates and recovery](docs/upgrade.md) |
| Evaluate deployment risks and debug protection | [Security model](docs/security.md) |
| 查看冷热分区和断电恢复流程 | [Flash 分区与凭据读写](docs/flash-layout.zh-CN.md) |
| Trace a passkey from registration to flash and back | [Credential storage and encryption](docs/credential-storage.md) |

After provisioning, connect the board's native USB port. In a WebAuthn-enabled site, choose the security key option. Release the sensor, then touch it when the LED flashes blue or yellow. Check the result in the browser.

## Development

The [architecture guide](docs/architecture.md) describes the memory map, boot state machine and USB protocol. See the [test guide](docs/testing.md) for host checks and hardware acceptance tests.

| Path | Contents |
| --- | --- |
| [src/app](src/app/) | OpenSK integration, user presence and credential storage |
| [src/boot](src/boot/) | Boot decisions, image verification and USB update receiver |
| [src](src/) | Shared drivers, flash access and memory layout |
| [tools](tools/) | SSH agent signer and USB management CLI |
| [scripts](scripts/) | Environment, build and test entry points |
| [tests](tests/) | Host tests, flash simulator and USB smoke tests |

Before submitting changes, run the [offline checks](docs/testing.md) and describe any hardware tests performed. Exclude signing keys, firmware dumps, credentials and identifying device logs from reports and patches.
