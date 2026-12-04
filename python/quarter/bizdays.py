# SPDX-License-Identifier: Apache-2.0
"""US bank business days: weekdays that are not US Federal Reserve holidays."""

from __future__ import annotations

import functools
from datetime import date, timedelta


def _nth_weekday(year: int, month: int, weekday: int, n: int) -> date:
    """The nth (1-based, or -1 for the last) given weekday of a month."""
    if n < 0:
        last = date(year + month // 12, month % 12 + 1, 1) - timedelta(days=1)
        return last - timedelta(days=(last.weekday() - weekday) % 7)
    first = date(year, month, 1)
    return first + timedelta(days=(weekday - first.weekday()) % 7 + 7 * (n - 1))


@functools.lru_cache(maxsize=32)
def bank_holidays(year: int) -> frozenset[date]:
    """US Federal Reserve holidays. One on a Sunday is observed on the Monday; one on a Saturday is not moved."""
    fixed = [date(year, m, d) for m, d in ((1, 1), (6, 19), (7, 4), (11, 11), (12, 25))]
    return frozenset({d + timedelta(days=1) if d.weekday() == 6 else d for d in fixed} | {
        _nth_weekday(year, 1, 0, 3), _nth_weekday(year, 2, 0, 3), _nth_weekday(year, 5, 0, -1),
        _nth_weekday(year, 9, 0, 1), _nth_weekday(year, 10, 0, 2), _nth_weekday(year, 11, 3, 4)})


def is_business_day(day: date) -> bool:
    return day.weekday() < 5 and day not in bank_holidays(day.year)


def business_days(a: date, b: date) -> int:
    """Business days after the earlier date, up to and including the later one."""
    lo, hi = sorted((a, b))
    n = 0
    while lo < hi:
        lo += timedelta(days=1)
        n += is_business_day(lo)
    return n


def add_business_days(day: date, n: int) -> date:
    """The day n business days after day (before it when n is negative)."""
    step = timedelta(days=1 if n >= 0 else -1)
    for _ in range(abs(n)):
        day += step
        while not is_business_day(day):
            day += step
    return day
