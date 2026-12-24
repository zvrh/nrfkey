"""Run a local WebAuthn registration and login via Windows Security."""

import argparse
from secrets import token_bytes

from fido2.client import DefaultClientDataCollector
from fido2.server import Fido2Server
from fido2.webauthn import (
    AuthenticatorAttachment,
    PublicKeyCredentialRpEntity,
    PublicKeyCredentialUserEntity,
    ResidentKeyRequirement,
    UserVerificationRequirement,
)


def registration(alg, resident=False):
    rp = PublicKeyCredentialRpEntity(id="nrfkey.test", name="NRFKey local test")
    server = Fido2Server(rp)
    server.allowed_algorithms = [a for a in server.allowed_algorithms if a.alg == alg]
    if not server.allowed_algorithms:
        raise ValueError("Algorithm unavailable in python-fido2")
    options, state = server.register_begin(
        PublicKeyCredentialUserEntity(id=token_bytes(32), name="Local test"),
        resident_key_requirement=(
            ResidentKeyRequirement.REQUIRED if resident else ResidentKeyRequirement.DISCOURAGED
        ),
        authenticator_attachment=AuthenticatorAttachment.CROSS_PLATFORM,
        user_verification=(
            UserVerificationRequirement.REQUIRED if resident else UserVerificationRequirement.DISCOURAGED
        ),
    )
    return server, options.public_key, state


def main():
    from fido2.client.windows import WindowsClient

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--alg", choices=["ES256", "ES384"], default="ES384")
    parser.add_argument(
        "--resident", action="store_true",
        help="Store a test passkey on the key and require user verification.",
    )
    args = parser.parse_args()
    alg = {"ES256": -7, "ES384": -35}[args.alg]
    client = WindowsClient(DefaultClientDataCollector("https://nrfkey.test"))
    server, options, state = registration(alg, args.resident)
    print(f"Registering {args.alg}. Choose the USB security key.", flush=True)
    response = client.make_credential(options)
    cred = server.register_complete(state, response).credential_data
    if cred is None or cred.public_key[3] != alg:
        raise ValueError("Unexpected credential algorithm")
    print("Registration passed. Choose the same key to sign in.", flush=True)
    request, state = server.authenticate_begin(
        [cred], user_verification=options.authenticator_selection.user_verification
    )
    result = client.get_assertion(request.public_key).get_response(0)
    print(f"Received {len(result.response.signature)} signature bytes.", flush=True)
    server.authenticate_complete(state, [cred], result)
    print(f"{args.alg} login verified")


if __name__ == "__main__":
    main()
