# Security model

[Overview](../README.md) / [Update policy](upgrade.md) / [Architecture](architecture.md)

NrfKey assumes a trusted provisioning workstation, bootloader and release signer. An attacker with unrestricted SWD access can read secrets, replace code and change boot state. Treat an unlocked board as a development device. Keep an independent recovery method for each account.

## Key management

| Material | Location and purpose | Handling |
| --- | --- | --- |
| Signing private key | Dedicated P-384 identity accessed through the SSH agent | Restrict agent access, require user confirmation where available and protect encrypted backups |
| Verification key | Embedded in the bootloader and applications, readable over USB | Publish the fingerprint through an authenticated channel |
| Device root secret | Dedicated flash page initialized on first boot | Never copy between devices or include in diagnostic dumps |
| Credentials and settings | Encrypted records in hot and cold flash pools | Full erase destroys access. The signing key cannot recover credentials |

The WebHID console reads the release public key from the running application, verifies the signed manifest with that key and compares the full key again after restart. The displayed fingerprint is informational. This checks consistency with the connected device. A device-reported key alone cannot authenticate the device or publisher. The bootloader independently verifies the signature with its embedded key.

The [release signer](build.md) submits one shared BOOT and A/B manifest to the agent for signing. A compromised workstation with agent access could request signatures for arbitrary firmware. Approve only expected requests on a trusted machine and avoid forwarding the signing agent.

A leaked signing key allows an attacker to sign malicious updates. Losing the signing key prevents further releases under that identity. Replacing the trust anchor requires reprovisioning. Arrange alternate account access before taking a device out of service.

## Protections and limits

**BOOT replacement.** The installed BOOT authenticates its successor. Stage 0 trusts the protected copy request and checks SHA-384 for integrity. It does not independently verify a publisher signature. A compromised BOOT or provisioning environment can replace the trust anchor. A valid signature does not guarantee a working bootloader. See [BOOT recovery](upgrade.md).

**Firmware authenticity.** The bootloader verifies ECDSA P-384 signatures with SHA-384. One signature binds the board, four versions and all three image addresses, lengths and payload digests. The device verifies the signed entry for the physical destination. The other payload is never needed on the device. Firmware bundles and USB traffic are readable. The status command exposes versions, active slot and lock configuration. A touch establishes physical presence only. The LED cannot authenticate the host or display the selected image digest.

**Rollback policy.** The device rejects decreasing release, component and security numbers. The security floor is the maximum of the installed BOOT and confirmed APP levels. After BOOT replacement, the confirmed APP remains bootable until a successful trial. Debug access or destructive reprovisioning can bypass the stored floor. See [version rules](upgrade.md).

**FIDO algorithms.** OpenSK uses software cryptography. Credentials support ES384 (-35) and ES256 (-7). Selection depends on the relying party's request. The PIN protocol also uses P-256. The update signing algorithm is independent of the credential algorithm.

**Device secrets.** On first boot the [key initialization code](../src/boot/secret.rs) uses the hardware random generator to create a 32-byte secret and a 32-byte salt. A SHA-384 checksum detects corruption. HKDF-SHA384 derives a storage key independent of release numbers. The bootloader passes the derived key through reserved RAM and restricts access to the root page with the hardware ACL.

**Credential storage.** The [store](../src/app/store.rs) uses XChaCha20-Poly1305 with a random 16-byte startup prefix and a counter for nonces. Associated data binds the logical format, pool, key and record kind so page recycling can move ciphertext. Each pool checks its own encrypted index digest on startup. Replaying a consistent snapshot of a single pool can roll back that pool independently. Metadata and old records can remain visible. Encryption does not prevent replay of a complete flash snapshot or protect keys from malicious trusted firmware. A FIDO reset does not guarantee physical removal of old records.

See [Credential storage and encryption](credential-storage.md) for key derivation, diagrams of both credential types, the flash record layout and the consequences of key exposure.

## Debug protection

The nRF52840 AAF0 through AAF9 path enables UICR.APPROTECT and applies FORCEPROTECT. For other nRF52840 variants, the console explains that only basic protection will be requested and asks for a second confirmation. This path sets UICR.APPROTECT without touching FORCEPROTECT. It offers less protection against physical attacks. Both paths require an eight-second hold and a matching reset request checked by BOOT. Consult the [Nordic revision table](https://docs.nordicsemi.com/r/bundle/comp_matrix_nrf52840/page/comp/nrf52840/nrf52840_ic_revision_overview.html) and [IN-141](https://docs-be.nordicsemi.com/bundle/IN/raw/resource/enus/in_141_v1.1.pdf).

> **Destructive recovery**
>
> Restoring SWD after locking requires a full erase. All credentials will be lost. There is no USB unlock command. Locking cannot undo any exposure that occurred before provisioning.

Before locking, check the firmware source, verify a signed update, back up the signing key and confirm alternate account access. Connect only the intended device.

1. Connect in the [WebHID console](../README.md#update-over-usb) and check the versions and SWD configuration.
2. Open advanced settings, select the SWD lock action and confirm the data-loss warning. If the basic protection warning appears, confirm it within 60 seconds to continue.
3. Release the sensor, then hold for **8 seconds** during fast red flashes. Let unexpected requests expire without touching the sensor.
4. After the device restarts, disconnect all power sources, including the probe. Reconnect and verify normal FIDO operation.
5. Check status again. It reports UICR configuration only. Verify independently with a probe that ordinary SWD memory reads are blocked. Decline recovery or erase prompts.

CTRL-AP ERASEALL requires fresh provisioning and credential enrollment afterward. See the Nordic references for the [debug interface](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/dif.html) and [access control lists](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/acl.html).

## Reporting a concern

Avoid posting secrets, account identifiers, raw flash contents or credential dumps. Share the affected component, build identifier and a minimal reproduction with synthetic data. Use a private reporting channel for sensitive details when available.
