import sys
from hashlib import sha256
from secrets import token_bytes
from subprocess import PIPE, Popen

from fido2 import cbor
from fido2.ctap2 import Ctap2
from fido2.ctap2.pin import ClientPin, PinProtocolV1, PinProtocolV2
from fido2.hid import CAPABILITY, CTAPHID
from fido2.webauthn import AuthenticatorData


class Simulator:
    capabilities = CAPABILITY.CBOR

    def __init__(self, proc):
        self.proc = proc

    def call(self, command, msg, event=None, on_keepalive=None):
        assert command == CTAPHID.CBOR
        proc = self.proc
        proc.stdin.write(len(msg).to_bytes(2, "big") + msg)
        proc.stdin.flush()
        size = int.from_bytes(proc.stdout.read(2), "big")
        reply = proc.stdout.read(size)
        assert size and len(reply) == size
        return reply


def exchange(proc, cmd, fields):
    msg = bytes([cmd]) + cbor.encode(fields)
    reply = Simulator(proc).call(CTAPHID.CBOR, msg)
    assert reply and reply[0] == 0, (cmd, reply[:1])
    return cbor.decode(reply[1:])


def verify(proc, alg, resident):
    rp = "example.test"
    challenge = token_bytes(32)
    user = token_bytes(16)
    reg = exchange(proc, 1, {
        1: challenge, 2: {"id": rp}, 3: {"id": user},
        4: [{"alg": alg, "type": "public-key"}], 7: {"rk": resident},
    })
    cred = AuthenticatorData(reg[2]).credential_data
    key = cred.public_key
    assert key[3] == alg
    key.verify(reg[2] + challenge, reg[3]["sig"])
    for i in range(12):
        digest = token_bytes(32)
        fields = {1: rp, 2: digest}
        if not resident or i % 2:
            fields[3] = [{"type": "public-key", "id": cred.credential_id}]
        assertion = exchange(proc, 2, fields)
        assert assertion[1]["id"] == cred.credential_id
        data = AuthenticatorData(assertion[2])
        assert data.rp_id_hash == sha256(rp.encode()).digest()
        assert data.is_user_present()
        key.verify(data + digest, assertion[3])
    print(f"alg={alg} rk={resident}: registration and 12 assertions verified")


def verify_pin(proc, alg, protocol):
    device = Simulator(proc)
    rp = "example.test"
    pin = token_bytes(8).hex()
    ClientPin(Ctap2(device), protocol).set_pin(pin)
    ctap = Ctap2(device)
    client = ClientPin(ctap, protocol)
    challenge = token_bytes(32)
    token = client.get_pin_token(pin, ClientPin.PERMISSION.MAKE_CREDENTIAL, rp)
    reg = ctap.make_credential(
        challenge, {"id": rp}, {"id": token_bytes(32), "name": "Test"},
        [{"type": "public-key", "alg": alg}],
        options={"rk": True},
        extensions={"credProtect": 3},
        pin_uv_param=protocol.authenticate(token, challenge),
        pin_uv_protocol=protocol.VERSION,
    )
    cred = reg.auth_data.credential_data
    assert reg.auth_data.is_user_verified() and cred.public_key[3] == alg
    listed = [{"type": "public-key", "id": cred.credential_id}]
    for lookup, login in [(None, None), (None, listed), (listed, listed)]:
        token = client.get_pin_token(pin, ClientPin.PERMISSION.GET_ASSERTION, rp)
        # Exercise a silent credential lookup followed by an interactive assertion.
        for touch in [False, True]:
            digest = token_bytes(32)
            result = ctap.get_assertion(
                rp, digest, allow_list=login if touch else lookup,
                options={"up": touch},
                pin_uv_param=protocol.authenticate(token, digest),
                pin_uv_protocol=protocol.VERSION,
            )
            assert result.auth_data.is_user_verified()
            assert result.auth_data.is_user_present() == touch
            assert result.credential["id"] == cred.credential_id
            result.verify(digest, cred.public_key)
    print(f"alg={alg} PIN protocol {protocol.VERSION}: resident login verified")


if __name__ == "__main__":
    for alg in [-7, -35]:
        for rk in [False, True]:
            with Popen([sys.argv[1]], stdin=PIPE, stdout=PIPE) as proc:
                verify(proc, alg, rk)
        for protocol in [PinProtocolV1(), PinProtocolV2()]:
            with Popen([sys.argv[1]], stdin=PIPE, stdout=PIPE) as proc:
                verify_pin(proc, alg, protocol)
