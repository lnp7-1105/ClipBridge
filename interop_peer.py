"""Synthetic peer for interop.test.mjs. Only accepts fixture names, never clipboard input."""
import base64
import binascii
import hmac
import json
import os
import re
import sys

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.kdf.hkdf import HKDF


SAMPLES = {
    "a": "合成 A 👩🏽‍💻\r\n  item.text\n",
    "b": "合成 B\n\thttps://example.org/交换",
}
SOURCE = "设备乙"


def encode(raw):
    return base64.b64encode(raw).decode("ascii")


def decode(text, size=None):
    if not isinstance(text, str):
        raise ValueError()
    raw = base64.b64decode(text, validate=True)
    if not raw or encode(raw) != text or (size is not None and len(raw) != size):
        raise ValueError()
    return raw


def aad(source, tag):
    return json.dumps([1, source, tag], ensure_ascii=False, separators=(",", ":")).encode()


class Peer:
    def __init__(self, root):
        if len(root) != 32:
            raise ValueError()

        def derive(purpose):
            return HKDF(algorithm=hashes.SHA256(), length=32, salt=b"",
                        info=b"clip-lab/" + purpose).derive(root)

        self.aes = AESGCM(derive(b"encryption"))
        self.dedup = derive(b"dedup")

    def seal(self, text, kind):
        tag = hmac.digest(self.dedup, text, "sha256").hex() if kind == "ordinary" else None
        nonce = os.urandom(12)
        sealed = self.aes.encrypt(nonce, text, aad(SOURCE, tag))
        return dict(v=1, source=SOURCE, tag=tag, nonce=encode(nonce),
                    data=encode(sealed[:-16]), auth=encode(sealed[-16:]))

    def open(self, packet):
        if not isinstance(packet, dict) or set(packet) != {"v", "source", "tag", "nonce", "data", "auth"}:
            raise ValueError()
        if type(packet["v"]) not in (int, float) or packet["v"] != 1:
            raise ValueError()
        source, tag = packet["source"], packet["tag"]
        if not isinstance(source, str) or not source:
            raise ValueError()
        if tag is not None and (not isinstance(tag, str) or not re.fullmatch("[0-9a-f]{64}", tag)):
            raise ValueError()
        return self.aes.decrypt(decode(packet["nonce"], 12),
                                decode(packet["data"]) + decode(packet["auth"], 16),
                                aad(source, tag))


def run():
    # The parent process supplies a trusted channel in place of in-person pairing.
    private = rsa.generate_private_key(public_exponent=65537, key_size=3072)
    public = private.public_key().public_bytes(serialization.Encoding.DER,
                                               serialization.PublicFormat.SubjectPublicKeyInfo)
    peer = None
    for line in sys.stdin.buffer:
        try:
            req = json.loads(line)
            op = req["op"]
            if op == "public" and peer is None:
                result = encode(public)
            elif op == "pair" and peer is None:
                oaep = padding.OAEP(mgf=padding.MGF1(hashes.SHA256()),
                                    algorithm=hashes.SHA256(), label=b"clip-lab/pair/1")
                peer = Peer(private.decrypt(decode(req["wrapped"], 384), oaep))
                del private
                result = True
            elif op == "seal" and peer:
                result = peer.seal(SAMPLES[req["sample"]].encode(), req["kind"])
            elif op == "check" and peer:
                # Return only a match flag, never send decrypted text to the harness.
                result = hmac.compare_digest(peer.open(req["packet"]), SAMPLES[req["sample"]].encode())
            else:
                raise ValueError()
        except InvalidTag:
            result = "authentication failed"
        except (ValueError, TypeError, KeyError, binascii.Error):
            result = "invalid input"
        print(json.dumps(result, ensure_ascii=True), flush=True)


if __name__ == "__main__" and not sys.stdin.isatty() and not sys.stdout.isatty():
    run()
