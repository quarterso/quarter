---
name: money-in-minor-units
description: Store, add, split, round and display money correctly, as integers in minor units (cents). Use whenever code handles prices, balances, Stripe amounts, invoices or currency, or someone reaches for a float, toFixed, or parseFloat on an amount.
---

# Money in minor units

Part of Cent, Quarter's finance-engineering skills. Read-only advice; it changes nothing by itself.

## Rules

1. **Keep every amount as an integer in the currency's minor unit**, with its currency code beside it:
   `{"amount": 1999, "currency": "usd"}` is $19.99. Never a float. `0.1 + 0.2 != 0.3` in binary floating point.
2. **The minor unit depends on the currency.** Most have two decimals. Stripe's API takes amounts in the minor
   unit: `1000` charges 10 USD, `10` charges 10 JPY. Stripe's zero-decimal currencies are BIF, CLP, DJF, GNF,
   JPY, KMF, KRW, MGA, PYG, RWF, UGX, VND, VUV, XAF, XOF and XPF. Look the exponent up; never assume 2.
3. **Stripe's special cases:**
   - ISK and UGX are sent as two-decimal values whose decimals are always 00 (5 ISK is `500`).
   - HUF and TWD charge with two decimals, but a manual payout must be divisible by 100.
4. **Outside Stripe, use the ISO 4217 minor-unit column.** Some currencies have three decimals, for example BHD,
   KWD, JOD, OMR and TND. On-chain tokens have their own `decimals` (USDC has 6); keep base units as integers.
5. **Parse text amounts exactly, and refuse what does not fit.** Use `Decimal` in Python, or split the string
   yourself in JavaScript. Never use `parseFloat` or `Number()`. An amount with more decimals than the currency
   allows is an error, not something to round silently.
6. **Round once, on purpose, and say which rule.** Half-even (banker's) and half-up give different cents. Tax and
   invoicing rules often name one. Round at the end of a line or total, not at every step.
7. **When you split an amount, the parts must add back to the total.** $100.00 in three is 3334, 3333 and 3333
   cents. Give the leftover cents to parts in a fixed order (largest remainder first, or first parts first).
8. **Never add amounts in different currencies.** Converting is a separate, dated step with a named rate.
9. **Format only for display, at the edge** (`Intl.NumberFormat`, `babel.numbers`), never in storage or maths.

## Python

```python
from decimal import Decimal

EXPONENT = {"jpy": 0, "krw": 0, "bhd": 3, "kwd": 3}  # default 2; fill from ISO 4217 or Stripe's list

def to_minor(text: str, currency: str) -> int:
    scaled = Decimal(text.strip()).scaleb(EXPONENT.get(currency.lower(), 2))
    if scaled != scaled.to_integral_value():
        raise ValueError(f"{text} has more decimals than {currency.upper()} allows")
    return int(scaled)

def split(total: int, parts: int) -> list[int]:
    base, left = divmod(total, parts)
    return [base + (1 if i < left else 0) for i in range(parts)]  # sums to total

assert split(10000, 3) == [3334, 3333, 3333]
```

## TypeScript

```ts
// Integers in minor units. Number is exact up to 2^53 - 1 (about 90 trillion dollars in cents); use bigint beyond.
function toMinor(text: string, exponent = 2): number {
  const m = /^(-?)(\d+)(?:\.(\d+))?$/.exec(text.trim());
  if (!m) throw new Error(`not an amount: ${text}`);
  const frac = m[3] ?? "";
  if (frac.length > exponent) throw new Error(`${text} has more than ${exponent} decimals`);
  const value = Number(m[2] + frac.padEnd(exponent, "0"));
  return m[1] ? -value : value;
}
```

## What this does not cover

- Exchange rates and currency conversion.
- Tax rounding rules for a given country or state.
- Accounting presentation (for example ASC 606 revenue recognition).

## Sources

- Stripe, Supported currencies: minor units, zero-decimal list and special cases. https://docs.stripe.com/currencies
  (read 2026-12-03)
- ISO 4217 currency codes and minor units, maintained by SIX for ISO.
  https://www.six-group.com/en/products-services/financial-information/data-standards.html
