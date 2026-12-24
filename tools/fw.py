"""NRFKey image format and SSH agent signing. Only public keys enter this tool."""

import sys
from base64 import b64decode
from contextlib import closing
from hashlib import sha384
from pathlib import Path
from struct import pack, unpack_from

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives import serialization as ser
from cryptography.hazmat.primitives.asymmetric import ec, utils

SLOTS = (0x20000, 0x60000)
HEADER = 512
MAX_BODY = 0x40000 - HEADER
MAX_BUNDLE = HEADER + 2 * MAX_BODY
MAGIC = b"NRFKMAN1"
BOARD = b"NRFK5284"
SIGNED = 136
SELECTOR = SIGNED + 96


def read_limited(path, limit):
    path = Path(path)
    if path.stat().st_size > limit:
        raise ValueError(f"File exceeds {limit} bytes: {path}")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"File exceeds {limit} bytes: {path}")
    return data


def public_point(data):
    """Normalize SEC1, OpenSSL public PEM or OpenSSH public keys."""
    if not data.startswith(b"\x04"):
        data = data.removeprefix(b"\xef\xbb\xbf").strip()
    if data.startswith(b"-----BEGIN PUBLIC KEY-----"):
        key = ser.load_pem_public_key(data)
    elif data.startswith(b"ecdsa-"):
        if len(data.splitlines()) != 1:
            raise ValueError("Provide exactly one OpenSSH public key")
        key = ser.load_ssh_public_key(data)
    else:
        if len(data) != 97 or data[0] != 4:
            raise ValueError("Expected a P-384 public key")
        key = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP384R1(), data)
    if not isinstance(key, ec.EllipticCurvePublicKey) or not isinstance(
        key.curve, ec.SECP384R1
    ):
        raise TypeError("Expected a P-384 public key")
    return key.public_bytes(ser.Encoding.X962, ser.PublicFormat.UncompressedPoint)


def public_text(pub):
    """Emit one OpenSSH public key without any local identity comment."""
    key = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP384R1(), pub)
    return key.public_bytes(ser.Encoding.OpenSSH, ser.PublicFormat.OpenSSH) + b"\n"


def agent_public_key(agent, name):
    """Use the same agent connection for name lookup and release signing."""
    if not name.strip():
        raise ValueError("Specify a nonempty SSH key comment.")
    matches = [key for key in agent.get_keys() if key.comment == name]
    if not matches:
        raise ValueError(f"No agent identity named {name!r}. Check ssh-add -L.")
    if len(matches) != 1:
        raise ValueError(
            f"Multiple identities named {name!r}. Use --public-key instead."
        )
    key = matches[0]
    if key.get_name() != "ecdsa-sha2-nistp384":
        raise ValueError(f"Agent identity {name!r} is not an ECDSA P-384 key.")
    point = public_point(f"{key.get_name()} {key.get_base64()}".encode("ascii"))
    print(f"Selected SSH identity {name!r}: {key.fingerprint}", flush=True)
    return point


def agent_identity(agent, pub):
    blob = b64decode(public_text(pub).split()[1])
    for identity in agent.get_keys():
        if identity.asbytes() == blob:
            return identity
    raise RuntimeError(
        "Matching P-384 identity unavailable. Check the SSH agent, unlock it and compare ssh-add -L."
    )


def signature(identity, header):
    from paramiko import Message

    # SSH signs the original bytes. Passing a digest here would hash twice.
    response = Message(bytes(identity.sign_ssh_data(header)))
    if response.get_text() != "ecdsa-sha2-nistp384":
        raise ValueError("Unexpected SSH signature algorithm")
    pair = Message(response.get_binary())
    raw = b"".join(pair.get_mpint().to_bytes(48, "big") for _ in range(2))
    if response.get_remainder() or pair.get_remainder():
        raise ValueError("Unexpected trailing SSH signature data")
    return raw


def check_payload(payload, slot):
    if not 8 <= len(payload) <= MAX_BODY or len(payload) % 4:
        raise ValueError("Invalid payload length")
    sp, pc = unpack_from("<II", payload)
    if not (
        0x20000008 <= sp <= 0x2003FF00
        and sp % 8 == 0
        and slot + HEADER <= pc < slot + HEADER + len(payload)
        and pc % 2
    ):
        raise ValueError("Incompatible vector table")


def sign_bundle(agent, pub, version, security, a, b):
    """Sign one canonical manifest after checking both linked payloads."""
    if not all(0 < n <= 0xFFFFFFFF for n in (version, security)):
        raise ValueError("Invalid version pair")
    manifest = pack("<8sII8s", MAGIC, version, security, BOARD)
    bodies = [data + b"\xff" * (-len(data) % 4) for data in (a, b)]
    for slot, body in zip(SLOTS, bodies):
        check_payload(body, slot)
        manifest += pack("<II", slot, len(body)) + sha384(body).digest()

    identity = agent_identity(agent, pub)
    print(f"Signing one A/B manifest with {identity.fingerprint}", flush=True)
    header = manifest + signature(identity, manifest)
    bundle = header.ljust(HEADER, b"\0") + b"".join(bodies)
    split_bundle(bundle, pub)
    return bundle


def verify_header(header, pub):
    if len(header) != HEADER or any(header[SELECTOR + 4 :]):
        raise ValueError("Invalid header length or padding")
    magic, version, security, board = unpack_from("<8sII8s", header)
    if (magic, board) != (MAGIC, BOARD) or not version or not security:
        raise ValueError("Unsupported manifest")
    entries = {}
    for base, offset in zip(SLOTS, (24, 80)):
        slot, length, digest = unpack_from("<II48s", header, offset)
        if slot != base or not 8 <= length <= MAX_BODY or length % 4:
            raise ValueError("Invalid signed slot descriptor")
        entries[slot] = (length, digest)

    sig = utils.encode_dss_signature(
        int.from_bytes(header[SIGNED : SIGNED + 48], "big"),
        int.from_bytes(header[SIGNED + 48 : SELECTOR], "big"),
    )
    ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP384R1(), pub).verify(
        sig, header[:SIGNED], ec.ECDSA(hashes.SHA384())
    )
    return (version, security), entries


def verify_body(body, slot, entry):
    check_payload(body, slot)
    if (len(body), sha384(body).digest()) != entry:
        raise ValueError("Payload does not match signed manifest")


def verify(image, pub, expected=None):
    version, entries = verify_header(image[:HEADER], pub)
    slot = unpack_from("<I", image, SELECTOR)[0]
    if slot not in SLOTS or (expected is not None and slot != expected):
        raise ValueError("Wrong slot")
    verify_body(image[HEADER:], slot, entries[slot])
    return version


def verify_bundle(bundle, pub):
    """Authenticate both payloads and return the signed versions and USB images."""
    if not HEADER + 16 <= len(bundle) <= MAX_BUNDLE:
        raise ValueError("Invalid bundle length")
    header = bundle[:HEADER]
    version, entries = verify_header(header, pub)
    if any(header[SELECTOR : SELECTOR + 4]):
        raise ValueError("Bundle slot selector must be zero")
    cursor = HEADER
    images = []
    for slot in SLOTS:
        end = cursor + entries[slot][0]
        body = bundle[cursor:end]
        verify_body(body, slot, entries[slot])
        # Only the routing field changes. Both descriptors are covered by the signature.
        images.append(
            header[:SELECTOR] + pack("<I", slot) + header[SELECTOR + 4 :] + body
        )
        cursor = end
    if cursor != len(bundle):
        raise ValueError("Trailing bundle data")
    return version, tuple(images)


def split_bundle(bundle, pub):
    return verify_bundle(bundle, pub)[1]


def factory(boot, image, pub):
    verify(image, pub, SLOTS[0])
    if not 8 <= len(boot) <= 0x1D000:
        raise ValueError("Boot size")
    record = pack("<II", 1, 1) + sha384(image[:HEADER]).digest() + bytes(48)
    record += sha384(record).digest() + b"NSK3"
    return (boot.ljust(0x1E000, b"\xff") + record).ljust(0x20000, b"\xff") + image


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["public", source, out]:
            point = public_point(read_limited(source, 16384))
            with Path(out).open("xb") as f:
                f.write(public_text(point))
        case ["sign", public, version, security, a, b, out]:
            pub = public_point(read_limited(public, 16384))
            from paramiko import Agent

            with closing(Agent()) as agent:
                bundle = sign_bundle(
                    agent,
                    pub,
                    int(version),
                    int(security),
                    read_limited(a, MAX_BODY),
                    read_limited(b, MAX_BODY),
                )
            with Path(out).open("xb") as f:
                f.write(bundle)
        case ["factory", boot, image, pub, out]:
            key = public_point(read_limited(pub, 16384))
            a, _ = split_bundle(read_limited(image, MAX_BUNDLE), key)
            Path(out).write_bytes(factory(read_limited(boot, 0x1D000), a, key))
        case _:
            sys.exit(
                "public INPUT OPENSSH_PUB | sign PUBLIC RELEASE SECURITY BIN_A BIN_B OUT | factory BOOT BUNDLE PUBLIC OUT"
            )
