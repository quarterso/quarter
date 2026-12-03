# Copyright 2026 the Quarter authors
# SPDX-License-Identifier: Apache-2.0
"""Tests for verify_receipt.py. Run: python3 -m unittest discover -s verifiers/python"""

import hashlib
import json
import os
import shutil
import tempfile
import unittest

import verify_receipt as v

VECTORS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "crates", "receipt", "vectors")

# RFC 8032 section 7.1, tests 1 to 3: public key, message, signature.
RFC_8032 = [
    (
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
        "",
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    ),
    (
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
        "72",
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
        "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
    ),
    (
        "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
        "af82",
        "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac"
        "18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
    ),
]


def read(name):
    with open(os.path.join(VECTORS, name), "rb") as f:
        return f.read()


def valid(data, **given):
    try:
        v.verify(data, **given)
        return True
    except v.Invalid:
        return False


class Ed25519(unittest.TestCase):
    def test_the_rfc_8032_vectors_verify(self):
        for key, message, signature in RFC_8032:
            key, message, signature = (bytes.fromhex(x) for x in (key, message, signature))
            self.assertTrue(v.ed25519_verify(key, message, signature))

    def test_any_changed_bit_fails(self):
        key, message, signature = (bytes.fromhex(x) for x in RFC_8032[2])
        self.assertFalse(v.ed25519_verify(key, message + b"\x00", signature))
        for i in range(8 * 64):
            forged = bytearray(signature)
            forged[i // 8] ^= 1 << (i % 8)
            self.assertFalse(v.ed25519_verify(key, message, bytes(forged)), i)
        for i in range(8 * 32):
            other = bytearray(key)
            other[i // 8] ^= 1 << (i % 8)
            self.assertFalse(v.ed25519_verify(bytes(other), message, signature), i)

    def test_an_s_at_or_above_the_group_order_is_refused(self):
        key, message, signature = (bytes.fromhex(x) for x in RFC_8032[0])
        s = int.from_bytes(signature[32:], "little") + v.L
        self.assertFalse(v.ed25519_verify(key, message, signature[:32] + s.to_bytes(32, "little")))

    def test_small_order_keys_and_points_are_refused(self):
        identity = (1).to_bytes(32, "little")
        # With the identity as key and as R, and S = 0, a lax verifier accepts any message.
        self.assertFalse(v.ed25519_verify(identity, b"anything", identity + bytes(32)))
        key, message, signature = (bytes.fromhex(x) for x in RFC_8032[0])
        self.assertFalse(v.ed25519_verify(key, message, identity + signature[32:]))
        order_two = (v.P - 1).to_bytes(32, "little")
        self.assertFalse(v.ed25519_verify(order_two, b"", order_two + bytes(32)))

    def test_a_bad_point_encoding_is_refused(self):
        self.assertIsNone(v._decode((v.P + 1).to_bytes(32, "little")))
        negative_zero = bytearray((1).to_bytes(32, "little"))
        negative_zero[31] |= 0x80
        self.assertIsNone(v._decode(bytes(negative_zero)))
        self.assertIsNone(v._decode((2).to_bytes(32, "little")))
        self.assertFalse(v.ed25519_verify(b"short", b"", bytes(64)))


class Canonical(unittest.TestCase):
    def test_keys_are_sorted_and_no_space_is_written(self):
        value = v.load(b' { "b" : [1, {"z": null, "a": true}], "a": "x\\n\\"y\\u00e9" } ')
        self.assertEqual(v.canonical(value), '{"a":"x\\n\\"yé","b":[1,{"a":true,"z":null}]}'.encode())

    def test_the_vector_result_hashes_to_what_the_receipts_state(self):
        stated = json.loads(read("receipts/0.json"))["statement"]["result_sha256"]
        self.assertEqual(v.result_sha256(v.load(read("result.json"))), stated)
        self.assertEqual(hashlib.sha256(read("result.json")).hexdigest(), stated)

    def test_what_has_more_than_one_spelling_is_refused(self):
        for bad in [
            b'{"a":1,"a":2}',
            b'{"rate":0.5}',
            b"[1e2]",
            b"[-0]",
            b"[NaN]",
            b"[9007199254740992]",
            b"[-9007199254740992]",
            '{"é":1}'.encode(),
            b"\xef\xbb\xbf{}",
            b'["\\ud800"]',
            b"[1] x",
            b"[" * 128 + b"]" * 128,
        ]:
            with self.assertRaises(v.Invalid, msg=bad):
                v.result_sha256(v.load(bad))
        for good in [b"[9007199254740991]", b"[true,null]", b"[" * 127 + b"]" * 127]:
            v.result_sha256(v.load(good))


class Merkle(unittest.TestCase):
    def test_every_path_of_every_tree_up_to_33_leads_to_its_root(self):
        def path(index, entries):
            if len(entries) < 2:
                return []
            k = 1 << ((len(entries) - 1).bit_length() - 1)
            if index < k:
                return path(index, entries[:k]) + [v.merkle_root(entries[k:])]
            return path(index - k, entries[k:]) + [v.merkle_root(entries[:k])]

        hashes = [hashlib.sha256(bytes([i])).digest() for i in range(33)]
        for n in range(1, 34):
            entries = hashes[:n]
            root = v.merkle_root(entries)
            for i, entry in enumerate(entries):
                p = path(i, entries)
                self.assertEqual(v.root_from_path(i, n, entry, p), root)
                if n > 1:
                    self.assertNotEqual(v.root_from_path((i + 1) % n, n, entry, p), root)
                self.assertIsNone(v.root_from_path(n, n, entry, p))


class Vectors(unittest.TestCase):
    def setUp(self):
        self.key = read("key.pub").decode().strip()
        self.receipts = [read("receipts/{}.json".format(i)) for i in range(3)]

    def test_every_vector_verifies_with_its_key_result_and_log(self):
        for i, data in enumerate(self.receipts):
            answer = v.verify(data, self.key, read("result.json"), os.path.join(VECTORS, "log"))
            self.assertEqual(answer["logged"]["index"], i)
            self.assertEqual(answer["logged"]["size"], 3)
            self.assertTrue(answer["proof_checked"])

    def test_every_one_bit_change_to_a_receipt_fails(self):
        for data in self.receipts:
            self.assertTrue(valid(data))
            for i in range(len(data)):
                forged = bytearray(data)
                forged[i] ^= 1
                self.assertFalse(valid(bytes(forged)), i)

    def test_a_changed_digit_in_the_result_fails(self):
        changed = read("result.json").replace(b'"records":3', b'"records":4')
        self.assertFalse(valid(self.receipts[0], result=changed))

    def test_another_key_fails(self):
        self.assertFalse(valid(self.receipts[0], key="0" * 64))
        self.assertFalse(valid(self.receipts[0], key=self.key.upper()))
        swapped = json.loads(self.receipts[0])
        swapped["key"] = RFC_8032[0][0]
        self.assertFalse(valid(json.dumps(swapped).encode()))

    def test_a_receipt_without_its_proof_still_verifies_and_reordered_fields_do_too(self):
        receipt = json.loads(self.receipts[1])
        bare = {name: receipt[name] for name in ("signature", "statement", "key")}
        self.assertTrue(valid(json.dumps(bare, indent=2).encode()))
        self.assertTrue(valid(json.dumps(dict(bare, log=None)).encode()))
        receipt["statement"]["inputs"].reverse()
        self.assertFalse(valid(json.dumps(receipt).encode()))

    def test_a_receipt_written_as_a_list_is_refused(self):
        receipt = json.loads(self.receipts[0])
        s = receipt["statement"]
        listed = [[s["check"], s["inputs"], s["result_sha256"], s["engine"], s["issued_at"]]]
        self.assertFalse(valid(json.dumps(listed + [receipt["key"], receipt["signature"]]).encode()))

    def test_a_changed_log_is_refused(self):
        with tempfile.TemporaryDirectory() as scratch:
            for name, change in [
                ("2026-11-25.leaves", lambda b: b.replace(b"6e8f", b"6e8e", 1)),
                ("2026-11-25.leaves", lambda b: b[:130]),
                ("2026-11-25.leaves", lambda b: b + b"e" * 64 + b"\n" + b"f" * 64 + b"\n"),
                ("2026-11-25.head", lambda b: b.replace(b'"size":3', b'"size":2')),
                ("2026-11-25.head", lambda b: b""),
            ]:
                log = os.path.join(scratch, "log")
                shutil.rmtree(log, ignore_errors=True)
                shutil.copytree(os.path.join(VECTORS, "log"), log)
                self.assertTrue(valid(self.receipts[1], log=log))
                with open(os.path.join(log, name), "rb") as f:
                    changed = change(f.read())
                with open(os.path.join(log, name), "wb") as f:
                    f.write(changed)
                self.assertFalse(valid(self.receipts[1], log=log), name)
            self.assertFalse(valid(self.receipts[1], log=os.path.join(scratch, "missing")))


if __name__ == "__main__":
    unittest.main()
