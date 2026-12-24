# Credential storage and encryption

[Overview](../README.md) / [Security model](security.md) / [Architecture](architecture.md)

For discoverable credentials, NRFKey encrypts the entire credential record before writing it to flash. For non-discoverable credentials, OpenSK embeds the private key in an encrypted and authenticated credential ID that the relying party stores.

| Credential type | What the relying party stores | What the device stores |
| --- | --- | --- |
| Discoverable (resident) | Public key and credential ID | Encrypted credential record including the private key, relying party ID and user data |
| Non-discoverable (non-resident) | Public key and an authenticated, encrypted credential ID containing the private key | Encrypted OpenSK master keys shared across these credentials |

The relying party is the service where you register the key. The firmware release signing key stays with the signer and cannot recover either type of credential.

## Device key initialization

The [bootloader](../src/boot/secret.rs) creates the device secret only when the root page and storage area are blank. A damaged root page stops startup. Replacing the secret would make existing records unreadable.

```mermaid
flowchart TD
    A[Bootloader starts application boot] --> B{Root initialized?}
    B -->|No| C{Root and storage blank?}
    C -->|No| X[Stop]
    C -->|Yes| D[Hardware RNG generates secret and salt]
    D --> E[Write root page with checksum and initialization marker]
    E --> F{SHA-384 checksum valid?}
    B -->|Yes| F
    F -->|No| X
    F -->|Yes| G[HKDF-SHA384 derives storage key]
    G --> H[Write derived key to reserved RAM]
    H --> I[Restrict root page access with hardware ACL]
    I --> J[Application copies key and clears handoff words]
    J --> K[Open encrypted store]
```

The root page holds a 32-byte random secret and a 32-byte salt in plaintext. The checksum detects corruption. It provides no authentication against a writer who can replace the entire page. The [boot sequence](../src/boot/mod.rs) restricts access before transferring control to the application.

HKDF-SHA384 uses the secret as input key material, the device salt and the exact context string `NRFKey/storage/v2`. The 32-byte output stays in application RAM while the [store](../src/app/store.rs) is open. The [application](../src/app/mod.rs) clears the handoff copy. Firmware release and security numbers do not enter the derivation, so an ordinary update preserves access.

## Discoverable credentials

```mermaid
flowchart TD
    A[OpenSK generates a signing key pair] --> B[Public key and credential ID to relying party]
    A --> C[Export private key bytes in RAM]
    C --> D[Encode algorithm and private key in CBOR]
    D --> E[Build credential record with user and relying party data]
    E --> F[XChaCha20-Poly1305 encryption]
    K[Storage key, nonce and associated data] --> F
    F --> G[(Flash record)]
    G --> H[Verify tag and decrypt on read]
    K --> H
    H -->|Valid| I[OpenSK imports the private key in RAM]
    H -->|Invalid| X[Reject record]
    I --> J[Sign an authorized assertion]
```

The OpenSK field name `wrapped_private_key` can be misleading. In this software backend, `PrivateKey::to_cbor` encodes the signature algorithm and the bytes returned by `export`. The ES256 and ES384 implementations export raw signing key bytes. CBOR adds structure without encrypting those bytes. The private key is available in RAM during registration and signing.

## Non-discoverable credentials

```mermaid
flowchart TD
    A[OpenSK generates random master keys on first use] --> B[Encrypt master key record with storage key]
    B --> C[(Device flash)]
    A --> D[AES-256-CBC with random IV]
    P[Private key and relying party hash in padded CBOR] --> D
    D --> E[Authenticate version, IV and ciphertext with HMAC-SHA256]
    A --> E
    E --> F[Credential ID stored by relying party]
    F --> G[Login request supplies credential ID]
    C --> H[Authenticate and decrypt master key record]
    G --> I[Verify HMAC before decryption]
    H --> I
    I -->|Valid| J[Decrypt and check relying party hash]
    J -->|Match| K[Sign an authorized assertion]
```

OpenSK uses separate encryption and authentication keys from its master key record. The device rejects invalid authentication codes and mismatched relying party hashes. Flash encryption protects the master keys. The credential ID travels separately, so these operations protect different objects.

The [firmware manifest](../Cargo.toml) pins the [OpenSK source](https://github.com/google/OpenSK/tree/ad8d921b0685a7d640f1fe5cd96297084673cde5/libraries/opensk/src). Follow `ctap/mod.rs` for the credential choice, `api/private_key.rs` and `api/crypto/rust_crypto.rs` for key export, and `api/key_store.rs` for credential ID wrapping.

## Flash record layout

The [record writer](../src/app/store.rs) appends fields in this order. Each record costs **52 bytes plus the payload and 0–3 bytes of alignment padding**. Bank headers are separate.

```text
Offset       Bytes   Field
0                4   Descriptor (16-bit record key and 16-bit payload length)
4                4   Bitwise complement of descriptor
8               24   Nonce
32               N   Ciphertext
32 + N          16   Poly1305 tag
48 + N           P   Padding to a four-byte boundary
48 + N + P       4   Commit word, programmed to zero last
```

The nonce combines a random 16-byte startup prefix with an eight-byte little-endian counter. The 12 bytes of associated data encode the bank generation, flash address and descriptor as three little-endian words. This binds the ciphertext to its location and metadata. During compaction the store decrypts live records and encrypts them again at their new addresses.

## What exposure means

| Exposed material | Consequence |
| --- | --- |
| Credential banks alone | Record identifiers, lengths and old records can be visible. Payloads remain encrypted without the storage key. |
| Storage key and banks | Discoverable private keys and OpenSK master keys can be recovered. Non-discoverable credentials also require the corresponding credential IDs. |
| Full flash including the root page | The root secret and salt allow the storage key to be derived again. |
| Application memory or malicious trusted firmware | Runtime keys and decrypted credentials may be accessible. |

Record authentication cannot establish the freshness of a complete flash snapshot. Firmware rollback policy does not provide credential snapshot protection. See the [security model](security.md) before provisioning or locking a device.
