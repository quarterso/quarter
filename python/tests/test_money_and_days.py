# SPDX-License-Identifier: Apache-2.0
"""Minor units per currency, and US bank business days. Moved with the code from the Quarter platform (D662)."""

import sys
import unittest
from datetime import date
from decimal import Decimal
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from quarter import bizdays, money


class Money(unittest.TestCase):
    def test_exponent_follows_the_processor_lists(self):
        self.assertEqual([money.exponent(c) for c in ("usd", "JPY", "krw", "kwd", None)], [2, 0, 0, 3, 2])

    def test_format(self):
        self.assertEqual(money.fmt(123456, "usd"), "1,234.56 USD")
        self.assertEqual(money.fmt(123456, "jpy"), "123,456 JPY")
        self.assertEqual(money.fmt(1500, "kwd"), "1.500 KWD")
        self.assertEqual(money.fmt(-5000, "krw", sign=True), "-5,000 KRW")
        self.assertEqual(money.fmt(250, "eur", sign=True), "+2.50 EUR")

    def test_to_minor_and_back(self):
        self.assertEqual(money.to_minor("1500", "jpy"), 1500)
        self.assertEqual(money.to_minor("12.345", "usd"), 1234)  # half to even
        self.assertEqual(money.to_minor("12.355", "usd"), 1236)
        self.assertEqual(money.to_minor(None, "usd"), 0)
        self.assertEqual(money.to_major(1500, "JPY"), Decimal(1500))
        self.assertEqual(money.to_major(1234, "usd"), Decimal("12.34"))


class BusinessDays(unittest.TestCase):
    def test_adding_skips_weekends_and_holidays(self):
        self.assertEqual(bizdays.add_business_days(date(2026, 5, 22), 3), date(2026, 5, 28))  # Memorial Day
        self.assertEqual(bizdays.add_business_days(date(2026, 5, 28), -3), date(2026, 5, 22))
        self.assertEqual(bizdays.add_business_days(date(2026, 11, 6), 1), date(2026, 11, 9))  # a weekend
        self.assertEqual(bizdays.business_days(date(2026, 11, 25), date(2026, 11, 30)), 2)  # Thanksgiving
        self.assertFalse(bizdays.is_business_day(date(2026, 11, 26)))

    def test_holidays(self):
        holidays = bizdays.bank_holidays(2026)
        self.assertIn(date(2026, 11, 26), holidays)  # Thanksgiving
        self.assertIn(date(2026, 1, 19), holidays)  # Martin Luther King Jr. Day
        self.assertNotIn(date(2026, 7, 3), holidays)  # July 4 on a Saturday is not moved
        self.assertIn(date(2022, 12, 26), bizdays.bank_holidays(2022))  # Christmas on a Sunday moves to Monday


if __name__ == "__main__":
    unittest.main()
