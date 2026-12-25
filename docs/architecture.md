# Firmware architecture

[Overview](../README.md) / [Security model](security.md) / [Update procedure](upgrade.md)

The bootloader verifies and starts one of two independently linked applications. An application update writes only the inactive slot. On acceptance, the bootloader changes the confirmed image identity. It never copies an application between slots.

## Flash layout

All addresses are hexadecimal. End addresses are exclusive. See the [shared layout](../src/layout.rs) and [linker configuration](../build.rs).

| Start | End | KiB | Purpose |
| --- | --- | ---: | --- |
| 0x00000 | 0x09000 | 36 | Fixed stage 0 |
| 0x09000 | 0x1C000 | 76 | Signed BOOT, vectors at 0x09200 |
| 0x1C000 | 0x1D000 | 4 | BOOT copy request |
| 0x1D000 | 0x1E000 | 4 | Device root secret |
| 0x1E000 | 0x20000 | 8 | Two boot state pages |
| 0x20000 | 0x60000 | 256 | Slot A, vector table at 0x20200 |
| 0x60000 | 0xA0000 | 256 | Slot B, vector table at 0x60200 |
| 0xA0000 | 0xEC000 | 304 | Cold records, 76 pages |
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

The [signer](../tools/fw.py) emits a DEFLATE ZIP with exactly five entries. The browser reads `manifest.json`, `manifest.sig`, `app-a.bin`, `app-b.bin` and `boot.bin` locally. It checks sizes, CRCs, addresses, vectors and SHA-384 digests, then reconstructs the following binary header. Integers are little-endian u32 unless otherwise specified.

| Bytes | Content |
| --- | --- |
| 0–7 | ASCII NRFKZIP1 |
| 8–11 | Release as major << 24, minor << 16 and patch combined by bitwise OR |
| 12–15 | Security level |
| 16–23 | ASCII NRFK5284 |
| 24–79 | APP A base, payload length and 48-byte SHA-384 |
| 80–135 | APP B descriptor in the same format |
| 136–191 | BOOT descriptor in the same format |
| 192–199 | APP counter followed by BOOT counter |
| 200–295 | P-384/SHA-384 signature over bytes 0–199, two 48-byte big-endian integers |
| 296–299 | Selected component base, checked against the physical target |
| 300–511 | Zero padding |

Only the selected image is transmitted. The authorized digest covers the complete header including the selector. The device verifies the signature and selected digest independently. A BOOT update requires a strictly increasing BOOT counter and release. APP must target the installed BOOT counter. The security floor is the maximum of the installed BOOT and confirmed APP levels.

If the installed BOOT manifest requires a higher APP counter, the device reports the confirmed APP release and a pending target. The APP installation must match the same signed fields. Otherwise the public version is the higher of the two installed release numbers. This derives completion from persistent, verified headers without a second version journal.

## BOOT replacement

After verifying the approved header, BOOT stages the package in the inactive application slot. After payload and vector checks, it records source, size and a SHA-384 digest over both fields and the staged bytes. The commit word is last. ACLs block application writes to the request, both slots and startup code.

On reset [stage 0](../src/stage0.rs) checks the request, [copies differing pages](../src/copy_boot.rs), checks readback and erases the request. A reset during copying repeats this operation from the intact source. Stage 0 checks the installed body digest before branching. The confirmed application and its selection state stay in place.

## USB interfaces

`CAFE:5284` exposes FIDO HID and a separate vendor HID collection (usage page 0xFF00, usage 1). The [WebHID console](../web/protocol.mjs) uses 64-byte reports without report IDs. Requests start with opcode, sequence and length. Responses start with opcode, sequence, status and length. Each field is one byte. Zero status means success. Payload follows immediately.

| Opcode (hex) | Payload and response |
| --- | --- |
| 00 | Return release, security, BOOT counter, APP counter, pending release (zero when complete), lock flag and slot as little-endian `<IIIIIBB` |
| 01, 02 | Return the first 49 and remaining 48 bytes of the SEC1 verification key |
| 03 | Match and consume a 16-byte receipt |
| 10 | Authorize a 48-byte header digest by touch and return a random 16-byte receipt |
| 11 | Request SWD lock with ASCII SWD. Enhanced protection requires an eight-second hold. Basic protection returns status 0x2B before touch |
| 12 | Acknowledge the basic protection warning with ASCII SWD as the next request within 60 seconds. Requires the same hold and returns a receipt |

The [bootloader receiver](../src/boot/transfer.rs) enumerates as `CAFE:5285`. Each 64-byte HID report has an operation byte (1 for write, 2 for commit), a length byte, two reserved bytes, a little-endian 32-bit offset and up to 56 payload bytes.

Send sequential, four-byte-aligned writes. End the header transfer exactly at offset 512. The receiver checks the approved digest and signed header before erasing the inactive slot. Each acknowledgment reports status at byte zero and the next offset at byte four. At commit the receiver checks the body digest before writing the header. For APP the installer verifies the completed image before recording PENDING.
