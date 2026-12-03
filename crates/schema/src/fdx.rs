// SPDX-License-Identifier: Apache-2.0
use crate::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FdxRule {
    Same,
    // A positive decimal in the currency's major unit.
    Magnitude,
    // Below zero DEBIT, otherwise CREDIT.
    Direction,
    // Through FDX_STATUS.
    Status,
}

// FDX API v6 Transaction names.
pub const FDX_TRANSACTION: &[(&str, &str, FdxRule)] = &[
    ("body.source.id", "transactionId", FdxRule::Same),
    ("body.source.account", "accountId", FdxRule::Same),
    ("body.occurred_at", "transactionTimestamp", FdxRule::Same),
    ("body.amount.minor", "amount", FdxRule::Magnitude),
    ("body.amount.minor", "debitCreditMemo", FdxRule::Direction),
    ("body.status", "status", FdxRule::Status),
];

// FDX has no void status, so a void line has no FDX form.
pub const FDX_STATUS: &[(Status, &str)] =
    &[(Status::Posted, "POSTED"), (Status::Pending, "PENDING")];
