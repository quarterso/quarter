#!/usr/bin/env python3
# Copyright 2026 the Quarter authors
# SPDX-License-Identifier: Apache-2.0
"""A second verifier for receipts, in Python 3 with the standard library only.

It exists to show that the receipt format can be checked from its written
description. It is a format check and a reference to read. It has had no
independent security review and it is slow, so do not use it as the only
check in front of a decision that matters.

Usage: verify_receipt.py [--key HEX] [--result FILE] [--log DIR] RECEIPT...

It prints one JSON line for each receipt and exits 0 only if every receipt is
valid. Without --key a receipt signed by any key is valid, so pass the key you
expect.
"""

import argparse
import datetime
import hashlib
import json
import os
import re
import sys

STATEMENT = b"open-finance-receipt/1 statement\n"
HEAD = b"open-finance-receipt/1 log head\n"
MAX_INPUTS = 100_000
MAX_INT = 2**53 - 1
MAX_U64 = 2**64 - 1
MAX_DEPTH = 127
MAX_FILE = 16 << 20
ENTRY = 65
MAX_ENTRIES = 1 << 20

# Ed25519 verification, RFC 8032 section 5.1.7. Nothing here is secret, so
# none of it needs to run in constant time.

P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
SQRT_M1 = pow(2, (P - 1) // 4, P)
IDENTITY = (0, 1, 1, 0)


def _add(p, q):
    """RFC 8032 section 5.1.4: add two points in extended coordinates."""
    a = (p[1] - p[0]) * (q[1] - q[0]) % P
    b = (p[1] + p[0]) * (q[1] + q[0]) % P
    c = 2 * p[3] * q[3] * D % P
    d = 2 * p[2] * q[2] % P
    e, f, g, h = b - a, d - c, d + c, b + a
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def _mul(k, p):
    out = IDENTITY
    while k > 0:
        if k & 1:
            out = _add(out, p)
        p = _add(p, p)
        k >>= 1
    return out


def _same(p, q):
    return (p[0] * q[2] - q[0] * p[2]) % P == 0 and (p[1] * q[2] - q[1] * p[2]) % P == 0


def _decode(encoded):
    """RFC 8032 section 5.1.3: a point from its 32 bytes, or None."""
    y = int.from_bytes(encoded, "little")
    sign = y >> 255
    y &= (1 << 255) - 1
    if y >= P:
        return None
    x2 = (y * y - 1) * pow(D * y * y + 1, P - 2, P) % P
    if x2 == 0:
        return None if sign else (0, y, 1, 0)
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P != 0:
        x = x * SQRT_M1 % P
    if (x * x - x2) % P != 0:
        return None
    if x & 1 != sign:
        x = P - x
    return (x, y, 1, x * y % P)


BASE = _decode((4 * pow(5, P - 2, P) % P).to_bytes(32, "little"))


def ed25519_verify(key, message, signature):
    """True when the 64-byte signature of message verifies under the 32-byte key.

    Stricter than the RFC's minimum, to match the Rust verifier: S must be below
    the group order, neither the key nor R may have small order, and the check
    is [S]B = R + [k]A with no multiplication by the cofactor.
    """
    if len(key) != 32 or len(signature) != 64:
        return False
    a = _decode(key)
    r = _decode(signature[:32])
    s = int.from_bytes(signature[32:], "little")
    if a is None or r is None or s >= L:
        return False
    if _same(_mul(8, a), IDENTITY) or _same(_mul(8, r), IDENTITY):
        return False
    k = int.from_bytes(hashlib.sha512(signature[:32] + key + message).digest(), "little") % L
    return _same(_mul(s, BASE), _add(r, _mul(k, a)))


# Canonical JSON and strict reading.


class Invalid(Exception):
    pass


def canonical(value):
    """The bytes that are hashed and signed: sorted keys, no spaces, UTF-8."""
    text = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return text.encode("utf-8")


def _refuse(text):
    raise Invalid("numbers are integers, with no fraction, exponent or minus zero")


def _integer(text):
    if text == "-0":
        _refuse(text)
    return int(text)


def _fields(pairs):
    out = {}
    for name, value in pairs:
        if name in out:
            raise Invalid("a key appears twice")
        out[name] = value
    return out


def load(data):
    """Parse JSON bytes, refusing what the Rust reader refuses."""
    try:
        return json.loads(
            data.decode("utf-8"),
            object_pairs_hook=_fields,
            parse_float=_refuse,
            parse_int=_integer,
            parse_constant=_refuse,
        )
    except (ValueError, RecursionError) as e:
        raise Invalid("not strict JSON: {}".format(e))


def _exact(value, depth=0):
    if isinstance(value, bool) or value is None or isinstance(value, str):
        return
    if isinstance(value, int):
        if not -MAX_INT <= value <= MAX_INT:
            raise Invalid("result numbers are integers from -(2^53 - 1) to 2^53 - 1")
        return
    # The Rust reader stops at 127 arrays or objects inside one another.
    if depth >= MAX_DEPTH:
        raise Invalid("the result is nested too deeply")
    if isinstance(value, list):
        for item in value:
            _exact(item, depth + 1)
    else:
        for name, item in value.items():
            if not name.isascii():
                raise Invalid("result keys are ASCII")
            _exact(item, depth + 1)


def result_sha256(result):
    """The hex SHA-256 of a result's canonical bytes."""
    _exact(result)
    try:
        return hashlib.sha256(canonical(result)).hexdigest()
    except UnicodeEncodeError:
        raise Invalid("result text is not valid Unicode")


# The receipt.

HEX32 = re.compile(r"[0-9a-f]{64}")
HEX64 = re.compile(r"[0-9a-f]{128}")
ID = re.compile(r"[!-~]{1,255}")
STAMP = re.compile(r"([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})\.([0-9]{6})Z")


def _text(value, pattern, what):
    if not isinstance(value, str) or not pattern.fullmatch(value):
        raise Invalid("{} is malformed".format(what))
    return value


def _count(value, what):
    if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= MAX_U64:
        raise Invalid("{} is malformed".format(what))
    return value


def _object(value, required, optional, what):
    if not isinstance(value, dict):
        raise Invalid("{} is not an object".format(what))
    names = set(value)
    if not required <= names or not names <= required | optional:
        raise Invalid("{} has missing or unknown fields".format(what))
    return value


def _check_statement(statement):
    _object(statement, {"check", "engine", "inputs", "issued_at", "result_sha256"}, set(), "statement")
    _text(statement["check"], ID, "check")
    _text(statement["engine"], ID, "engine")
    _text(statement["result_sha256"], HEX32, "result_sha256")
    stamp = STAMP.fullmatch(_text(statement["issued_at"], STAMP, "issued_at"))
    try:
        datetime.datetime(*(int(part) for part in stamp.groups()))
    except ValueError:
        raise Invalid("issued_at is not a real time")
    inputs = statement["inputs"]
    if not isinstance(inputs, list) or len(inputs) > MAX_INPUTS:
        raise Invalid("inputs is malformed")
    for one in inputs:
        _text(one, HEX32, "an input")
    if any(a >= b for a, b in zip(inputs, inputs[1:])):
        raise Invalid("inputs are version hashes in ascending order, each once")


def _check_receipt(receipt):
    _object(receipt, {"statement", "key", "signature"}, {"log"}, "the receipt")
    _check_statement(receipt["statement"])
    _text(receipt["key"], HEX32, "key")
    _text(receipt["signature"], HEX64, "signature")
    proof = receipt.get("log")
    if proof is not None:
        _object(proof, {"index", "size", "path", "head_signature"}, set(), "log")
        _count(proof["index"], "log.index")
        _count(proof["size"], "log.size")
        _text(proof["head_signature"], HEX64, "log.head_signature")
        if not isinstance(proof["path"], list):
            raise Invalid("log.path is malformed")
        for one in proof["path"]:
            _text(one, HEX32, "a log.path entry")


def _signed(key, domain, body, signature):
    return ed25519_verify(bytes.fromhex(key), domain + canonical(body), bytes.fromhex(signature))


# The log: an RFC 9162 Merkle tree over receipt hashes, with a signed head.


def _leaf(entry):
    return hashlib.sha256(b"\x00" + entry).digest()


def _node(left, right):
    return hashlib.sha256(b"\x01" + left + right).digest()


def merkle_root(entries):
    if not entries:
        return hashlib.sha256(b"").digest()
    if len(entries) == 1:
        return _leaf(entries[0])
    k = 1 << ((len(entries) - 1).bit_length() - 1)
    return _node(merkle_root(entries[:k]), merkle_root(entries[k:]))


def root_from_path(index, size, entry, path):
    """RFC 9162 section 2.1.3.2: the root a path leads to, or None."""
    if index >= size:
        return None
    f, s = index, size - 1
    r = _leaf(entry)
    for p in path:
        if s == 0:
            return None
        if f & 1 or f == s:
            r = _node(p, r)
            while f & 1 == 0 and f != 0:
                f >>= 1
                s >>= 1
        else:
            r = _node(r, p)
        f >>= 1
        s >>= 1
    return r if s == 0 else None


def _read(path, cap):
    with open(path, "rb") as f:
        data = f.read(cap + 1)
    if len(data) > cap:
        raise Invalid("{} is over its size limit".format(path))
    return data


def _check_log(directory, receipt, entry, proved):
    day = receipt["statement"]["issued_at"][:10]
    try:
        leaves = _read(os.path.join(directory, day + ".leaves"), (MAX_ENTRIES + 1) * ENTRY)
        head = load(_read(os.path.join(directory, day + ".head"), 4096))
    except OSError:
        raise Invalid("the log holds no signed receipts for {}".format(day))
    _object(head, {"size", "root", "signature"}, set(), "the log head")
    size = _count(head["size"], "the head size")
    _text(head["root"], HEX32, "the head root")
    _text(head["signature"], HEX64, "the head signature")
    signed = size * ENTRY
    # One entry past the head is an append that was cut off before its head was signed.
    if signed > len(leaves) or len(leaves) - signed > ENTRY:
        raise Invalid("the log for {} does not match the size its head signs".format(day))
    entries = []
    for i in range(size):
        line = leaves[i * ENTRY : (i + 1) * ENTRY]
        if not re.fullmatch(rb"[0-9a-f]{64}\n", line):
            raise Invalid("entry {} of the log for {} is not a receipt hash".format(i, day))
        entries.append(bytes.fromhex(line[:64].decode("ascii")))
    tree = {"day": day, "root": head["root"], "size": size}
    if merkle_root(entries).hex() != head["root"] or not _signed(receipt["key"], HEAD, tree, head["signature"]):
        raise Invalid("the log for {} does not match its signed head".format(day))
    if entry not in entries:
        raise Invalid("the receipt is not in the log for {}".format(day))
    index = entries.index(entry)
    proof = receipt.get("log")
    if proof is not None:
        if proof["index"] != index or proof["size"] > size or merkle_root(entries[: proof["size"]]) != proved:
            raise Invalid("the log for {} is not the log the receipt's proof was signed over".format(day))
    return {"day": day, "index": index, "size": size, "root": head["root"]}


def verify(data, key=None, result=None, log=None):
    """Check one receipt given as bytes. Returns a summary or raises Invalid.

    key is the expected public key in hex, result is the answer as JSON bytes,
    and log is a directory holding the day's log files.
    """
    if key is not None:
        _text(key, HEX32, "the expected key")
    receipt = load(data)
    _check_receipt(receipt)
    if key is not None and key != receipt["key"]:
        raise Invalid("the receipt is not signed by the expected key")
    statement = receipt["statement"]
    if not _signed(receipt["key"], STATEMENT, statement, receipt["signature"]):
        raise Invalid("the signature does not verify under the receipt's key")
    entry = hashlib.sha256(
        canonical({"key": receipt["key"], "signature": receipt["signature"], "statement": statement})
    ).digest()
    proof = receipt.get("log")
    proved = None
    if proof is not None:
        path = [bytes.fromhex(h) for h in proof["path"]]
        proved = root_from_path(proof["index"], proof["size"], entry, path)
        if proved is None:
            raise Invalid("the inclusion proof fits no tree of its size")
        tree = {"day": statement["issued_at"][:10], "root": proved.hex(), "size": proof["size"]}
        if not _signed(receipt["key"], HEAD, tree, proof["head_signature"]):
            raise Invalid("the inclusion proof's head signature does not verify")
    logged = None if log is None else _check_log(log, receipt, entry, proved)
    if result is not None and result_sha256(load(result)) != statement["result_sha256"]:
        raise Invalid("the result does not hash to the receipt's result_sha256")
    return {
        "valid": True,
        "issued_at": statement["issued_at"],
        "key": receipt["key"],
        "key_pinned": key is not None,
        "result_checked": result is not None,
        "proof_checked": proof is not None,
        "logged": logged,
    }


def main(argv):
    parser = argparse.ArgumentParser(description="Verify receipts offline.")
    parser.add_argument("receipts", nargs="+", metavar="RECEIPT")
    parser.add_argument("--key", metavar="HEX", help="the public key the receipts must be signed by")
    parser.add_argument("--result", metavar="FILE", help="the result the receipts were issued for")
    parser.add_argument("--log", metavar="DIR", help="a directory holding the log files")
    args = parser.parse_args(argv)
    ok = True
    for path in args.receipts:
        try:
            result = None if args.result is None else _read(args.result, MAX_FILE)
            answer = verify(_read(path, MAX_FILE), args.key, result, args.log)
        except (Invalid, OSError) as e:
            ok = False
            answer = {"valid": False, "error": str(e)}
        print(json.dumps(answer, sort_keys=True))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
