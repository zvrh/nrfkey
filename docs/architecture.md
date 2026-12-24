# Firmware architecture

[Overview](../README.md) / [Security model](security.md) / [Update procedure](upgrade.md)

The bootloader verifies and starts one of two independently linked applications. An update writes only the inactive slot. On acceptance, the bootloader changes the confirmed image identity. It never copies an application between slots.

## Flash layout

All addresses are hexadecimal. End addresses are exclusive. See the [shared layout](../src/layout.rs) and [linker configuration](../build.rs).

| Start | End | KiB | Purpose |
| --- | --- | ---: | --- |
| 0x00000 | 0x1D000 | 116 | Bootloader and verification key |
| 0x1D000 | 0x1E000 | 4 | Device root secret |
| 0x1E000 | 0x20000 | 8 | Two boot state pages |
| 0x20000 | 0x60000 | 256 | Slot A, vector table at 0x20200 |
| 0x60000 | 0xA0000 | 0xEC000 | 304 | Cold records, 76 pages |
| 0xEC000 | 0xF0000 | 16 | Cold commit journal, 4 pages |
| 0xF0000 | 0xF4000 | 16 | Hot records, 4 pages |
| 0xF4000 | 0x100000 | 48 | Hot commit journal, 12 pages |

Each application reserves 512 bytes for its signed header. The last 256 bytes of RAM are reserved for boot handoff. The application clears the derived key from the mailbox as it reads it.

The [credential store](../src/app/store.rs) uses four independent sequential-storage maps. The global signature counter and failed PIN count use the hot pool. All other keys use the cold pool. Each pool has a separate encrypted journal to check the latest record set after a reset. See [record layout and recovery](credential-storage.md#flash-record-layout) and the [flash diagrams in Chinese](flash-layout.zh-CN.md).

## Boot decisions

The [installer](../src/boot/install.rs) selects the newest committed snapshot with a valid checksum. Each snapshot holds a sequence number, phase, confirmed header digest and candidate header digest. The replacement page is verified before the previous page is erased.

| Phase | Action |
| --- | --- |
| STABLE | Locate the confirmed image by header digest, verify it and boot it |
| PENDING | Recheck the candidate and version policy. Save TESTING before transferring control |
| TESTING | Accept the candidate only after an explicit confirmation reset. Otherwise restore the previous confirmed image |

During a trial the credential pools are read-only. The bootloader arms a 60-second watchdog before jumping to the candidate. The touch self-test waits up to one second for a valid scan. If it times out, the candidate reboots without confirming. After initialization and successful self-tests the candidate resets to confirm. Recovery requires the recorded confirmed image to remain valid. A larger release number alone never selects a slot.

## Shared release manifest

The [signer](../tools/fw.py) builds a single 136-byte manifest covering both linked applications. One ECDSA P-384 signature authenticates it. The release bundle contains one 512-byte header followed by the A and B payloads in that order. Payload lengths and SHA-384 digests include any 0xFF padding needed for four-byte alignment.

The header uses little-endian 32-bit integers except for the signature components. Byte ranges are inclusive.

| Bytes | Field |
| --- | --- |
| 0-7 | Manifest magic `NRFKMAN1` |
| 8-11 | Release number |
| 12-15 | Security number |
| 16-23 | Board identifier `NRFK5284` |
| 24-27 | Slot A base address, 0x20000 |
| 28-31 | Slot A payload length |
| 32-79 | Slot A payload SHA-384 |
| 80-83 | Slot B base address, 0x60000 |
| 84-87 | Slot B payload length |
| 88-135 | Slot B payload SHA-384 |
| 136-231 | ECDSA P-384/SHA-384 signature over bytes 0-135, stored as two 48-byte big-endian integers r and s |
| 232-235 | Slot selector, zero in a bundle or the target slot base in an installed image |
| 236-511 | Reserved, all zero |

The host verifies the signature and both payloads before selecting the inactive image. It fills in the selector and sends the resulting header followed by just that payload. The factory builder uses the same procedure for slot A.

The selector sits outside the signature. The bootloader determines the destination independently, requires the selector to match it and checks both signed slot addresses. It takes the length and digest only from the signed entry for that physical slot. Authorization and boot snapshots use the SHA-384 digest of the full 512-byte header including the selector, so the two installed headers have distinct identities.

Each 256 KiB slot holds up to 261,632 payload bytes. For aligned lengths A and B, the bundle size is 512 + A + B bytes. A USB update transfers 512 + A or 512 + B image bytes, excluding HID framing. The bootloader also validates the initial stack pointer and reset vector before running the image.

## USB interfaces

The normal application uses USB ID `CAFE:5284`. The [management client](../tools/device.py) sends vendor requests inside CTAPHID_CBOR. Request bytes below are hexadecimal.

| Request | Behavior |
| --- | --- |
| `43 00` | Return a success byte and a 10-byte little-endian status record. Format `<IIBB` contains release, security, lock configuration and slot (0 for A, 1 for B) |
| `43 01` | Read the firmware verification key without a touch. The success byte is followed by a 97-byte uncompressed SEC1 P-384 point (0x04, X, Y) |
| `43 03` + 16 bytes | Match and consume the maintenance receipt after restart |
| `43 10` + 48 bytes | Request an update bound to the SHA-384 digest of the selected image header. After a hold, pass the digest in reserved RAM and reset into the receiver |
| `43 11 53 57 44` | Request debug protection subject to hardware checks and a separate hold gesture |

Update and lock authorizations that trigger a reset return a success byte followed by 16 random bytes. The receipt stays in reserved RAM at offset 64 through software resets and is cleared on a match or a non-software startup. It detects accidental replacement even when two boards share a release key. A malicious USB device could fabricate responses. No persistent device identifier is published.

A polling gap over 30 ms, a stale scan or multiple sensor transitions between polls invalidates the gesture. Release the sensor before a new hold.

While waiting for update authorization, the application sends CTAPHID keepalives about every 100 ms and on phase changes. UPNEEDED indicates a fresh press is needed. PROCESSING indicates an active hold. Only the final success response confirms authorization. Requests from other channels receive a busy response. Cancellation or reinitialization on the requesting channel aborts the hold.

The [bootloader receiver](../src/boot/transfer.rs) enumerates as `CAFE:5285`. Each 64-byte HID report has an operation byte (1 for write, 2 for commit), a length byte, two reserved bytes, a little-endian 32-bit offset and up to 56 payload bytes.

Send sequential, four-byte-aligned writes. End the header transfer exactly at offset 512. The receiver checks the approved digest and signed header before erasing the inactive slot. Each acknowledgment reports status at byte zero and the next offset at byte four. At commit the receiver checks the body digest before writing the header. The installer verifies the completed image before recording PENDING.
