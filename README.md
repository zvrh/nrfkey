# NrfKey

NrfKey is USB FIDO2 security key firmware for the Nordic nRF52840. It integrates [Google OpenSK](https://github.com/google/OpenSK) with [Embassy](https://embassy.dev/) and uses a capacitive touch electrode and a single RGB LED for user interaction. See the [wiring guide](docs/hardware.md) before flashing.

- Authenticate over USB HID with ES256 and ES384 support.
- Store credentials in encrypted on-device flash.
- Install signed application and BOOT updates via WebHID. The bootloader runs the new image directly from the inactive slot and restores the confirmed image if the trial fails.

> **Security notice**
>
> This is experimental firmware. Do not rely on it as your only way to access an account. Review the [security model](docs/security.md) before enrolling credentials or disabling debug access.

## Quick start

Run these commands from the repository root in Bash on Linux or Git Bash on Windows. If you already have a compatible device and a signed bundle, skip to [Update over USB](#update-over-usb).

### Set up the build environment

Install the [prerequisites](docs/build.md#prepare-the-toolchain) and prepare the Rust toolchain. Cargo fetches the pinned Google OpenSK revision on the first build or test run. Install Node.js 22+ for the optional offline tests.

~~~bash
uv run scripts/setup.py
uv run scripts/test.py  # Optional checks
~~~

### Build and sign

Unlock your [P-384 SSH agent identity](docs/build.md#choose-a-signing-identity). Replace `NrfKey firmware signing` with its exact comment from `ssh-add -L`. Set the four [release fields](docs/build.md#sign-a-release) in Cargo.toml. Approve one signature for BOOT and both APP images.

~~~bash
ssh-add -L
uv run scripts/build.py --key-name "NrfKey firmware signing"
~~~

For an unsigned build only, use `uv run scripts/build.py --compile-only --public-key keys/dev.pub`.

### Install on a blank board

**Use the factory image only for first provisioning.** Reflashing can destroy credentials. Check [3.3 V compatibility and wiring](docs/hardware.md), install probe-rs and connect one SWD probe.

~~~bash
probe-rs download --chip nRF52840_xxAA --binary-format bin --base-address 0 \
  --verify dist/nrfkey-0.2.4-factory.bin &&
  probe-rs reset --chip nRF52840_xxAA
~~~

### Update over USB

Serve only the [WebHID console](web/) from the repository root.

~~~bash
uv run python -m http.server 8000 --bind 127.0.0.1 --directory web
~~~

Open [NrfKey](http://127.0.0.1:8000/) in desktop Chrome or Edge. Connect one device and choose **连接设备**. The console automatically verifies the update signature with the device's release key. A freshly provisioned device should report slot A.

Select the signed `nrfkey-<version>.zip` once. The console verifies all three images and enables the required actions. Choose **更新 BOOT** first when offered, then **更新 APP** after reconnection. For each action, release the sensor, hold for five seconds when purple flashes slowly and release on green. If prompted, select **NrfKey DFU**. Keep USB connected until the console verifies the receipt.

BOOT updates require a strictly increasing release number. Stage 0 stays fixed. Read the [update and recovery guide](docs/upgrade.md) before updating BOOT.

## Use a device

| Goal | Start here |
| --- | --- |
| Assemble a board or interpret the LED | [Hardware and controls](docs/hardware.md) |
| Configure SSH agent signing and build a release | [Build and sign](docs/build.md) |
| Provision a blank board with an SWD probe | [First flash and troubleshooting](docs/flashing.md) |
| Update the application or BOOT | [USB updates and recovery](docs/upgrade.md) · [中文](docs/upgrade.zh-CN.md) |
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
| [tools](tools/) | SSH agent signing and image packaging |
| [web](web/) | Browser-based USB maintenance |
| [scripts](scripts/) | Environment, build and test entry points |
| [tests](tests/) | Host tests, flash simulator and USB smoke tests |

Before submitting changes, run the [offline checks](docs/testing.md) and describe any hardware tests performed. Exclude signing keys, firmware dumps, credentials and identifying device logs from reports and patches.
