---
name: business-days-and-arrivals
description: Compute US bank business days, Federal Reserve holidays and when a payout or ACH payment should arrive. Use when code adds "2 business days", schedules a payout, decides a payment is late, or checks a bank statement date.
---

# Business days and arrivals

Part of Cent, Quarter's finance-engineering skills.

## Rules

1. **A US bank business day is a weekday that is not a Federal Reserve holiday.** Weekends and holidays move no
   ACH money. Never add calendar days and call them business days.
2. **The Fed's holiday rules:**
   - A holiday on a Sunday closes the Fed the following Monday.
   - A holiday on a Saturday is not moved: the Reserve Banks are open the Friday before. Only the Board of
     Governors closes that Friday.
   - So in 2026, July 4 is a Saturday and July 3 is still a business day. In 2027, July 4 is a Sunday and July 5
     is not.
3. **The holidays:** New Year's Day, Martin Luther King Jr.'s Birthday, Washington's Birthday, Memorial Day,
   Juneteenth, Independence Day, Labor Day, Columbus Day, Veterans Day, Thanksgiving Day and Christmas Day.
   - 2026: Jan 1, Jan 19, Feb 16, May 25, Jun 19, Jul 4 (Sat), Sep 7, Oct 12, Nov 11, Nov 26, Dec 25.
   - 2027: Jan 1, Jan 18, Feb 15, May 31, Jun 19 (Sat), Jul 4 (Sun, so closed Jul 5), Sep 6, Oct 11, Nov 11,
     Nov 25, Dec 25 (Sat).
   - Use a tested calendar function and check it against the Fed's K.8 page each year. Do not paste a list and
     forget it.
4. **Keep dates and instants apart.**
   - A posting date, value date or payout arrival date is a calendar date with no time.
   - A timestamp is an instant in UTC.
   - Turn a timestamp into a business date in the bank's own time zone, not the server's.
5. **Stripe payouts carry an expected arrival date.**
   - It is `arrival_date` on the payout, and `payout_expected_arrival_date` in the Payouts report (a UTC date).
   - Compare the bank's posting date with that date. A credit a business day or two later is late, not missing.
   - Quarter's own rule looks from the expected date up to 3 business days after it. That is Quarter's choice, not
     a Stripe or Nacha rule.
6. **"Missing" needs evidence.** Call a payment missing only when the bank data covers the whole window. If the
   statement ends before the window closes, the honest answer is "not yet known".

## Python

```python
from datetime import date, timedelta

def business_days_after(day: date, n: int, holidays: set[date]) -> date:
    """The day n business days after day (holidays: the Fed's observed closures)."""
    while n:
        day += timedelta(days=1)
        if day.weekday() < 5 and day not in holidays:
            n -= 1
    return day
```

Quarter's open repository has a tested version: `verify/fedcal.py` (holidays, observed dates and business days)
and `verify/arrivals.py` (expected arrival times by bank).

## What this does not cover

- Same Day ACH submission windows and FedACH processing times. Take them from the Fed's FedACH schedule and your
  bank's own cutoffs, which can be earlier.
- Fedwire hours, card settlement timing, and RTP or FedNow (they run every day).
- Non-US calendars (TARGET2, UK bank holidays and others).

## Sources

- Federal Reserve, K.8 Holidays Observed by the Federal Reserve System 2026-2030.
  https://www.federalreserve.gov/aboutthefed/k8.htm (read 2026-12-03)
- Stripe, Payouts report columns (`payout_expected_arrival_date`: "Dates in UTC").
  https://docs.stripe.com/reports/report-types/balance (read 2026-12-03)
- Nacha, Same Day ACH. https://www.nacha.org/same-day-ach
