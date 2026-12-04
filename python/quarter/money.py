# SPDX-License-Identifier: Apache-2.0
"""Minor units per currency, the one place that knows a currency's exponent.

Stripe's lists (docs.stripe.com/currencies) are the reference: zero-decimal currencies have no minor unit, so
1000 JPY is stored as 1000, and three-decimal currencies store 1.000 KWD as 1000. Everything else is two."""

from __future__ import annotations

from decimal import ROUND_HALF_EVEN, Decimal

ZERO_DECIMAL = frozenset({"bif", "clp", "djf", "gnf", "jpy", "kmf", "krw", "mga", "pyg", "rwf", "ugx", "vnd",
                          "vuv", "xaf", "xof", "xpf"})
THREE_DECIMAL = frozenset({"bhd", "jod", "kwd", "omr", "tnd"})


def exponent(currency: str | None) -> int:
    cur = (currency or "").lower()
    return 0 if cur in ZERO_DECIMAL else 3 if cur in THREE_DECIMAL else 2


def to_major(minor: int, currency: str | None) -> Decimal:
    return Decimal(minor).scaleb(-exponent(currency))


def to_minor(major, currency: str | None) -> int:
    """A major-unit amount (str, int, float or Decimal) to integer minor units, half to even."""
    value = major if isinstance(major, Decimal) else Decimal(str(major or 0))
    return int(value.scaleb(exponent(currency)).quantize(Decimal(1), rounding=ROUND_HALF_EVEN))


def fmt(minor: int, currency: str | None, sign: bool = False) -> str:
    """'1,234.56 USD', '1,234 JPY'; sign=True always shows + or -."""
    exp = exponent(currency)
    text = f"{to_major(minor, currency):{'+' if sign else ''},.{exp}f}"
    return f"{text} {(currency or '').upper()}".strip()
