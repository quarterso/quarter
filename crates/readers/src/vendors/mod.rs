// SPDX-License-Identifier: Apache-2.0
use std::collections::HashSet;

use crate::csv::{MAX_FILE_BYTES, footer, refuse, rows};
use crate::{Error, bank_details, mask};

pub const MAX_ROWS: usize = 20_000;
pub const MAX_CELL: usize = 512;
const HEADER_ROWS: usize = 10;
// Header names a vendor list gives its tax ids, found when no column is named.
const TAX_IDS: &[&str] = &[
    "tax id",
    "taxid",
    "tax number",
    "tax id number",
    "tax identification number",
    "ein",
    "tin",
    "vat number",
    "business id no.",
    "taxnumber",
];

// A column left None is the system's own, as own() names them.
pub struct Columns<'a> {
    pub system: &'a str,
    pub id: Option<&'a str>,
    pub name: Option<&'a str>,
    pub account: Option<&'a str>,
    pub routing: Option<&'a str>,
    pub tax_id: Option<&'a str>,
}

// The raw account lives only here, for the store to key; it is never kept or shown.
pub struct Vendor {
    pub id: String,
    pub name: String,
    pub bank: Option<(String, String)>,
    pub tax_id: Option<String>,
}

pub struct List {
    pub vendors: Vec<Vendor>,
    // The column each vendor is keyed by; None when the export has no id and the name is the key.
    pub key: Option<String>,
    // Rows a report puts above its header or after its last vendor.
    pub title_rows: usize,
    pub footer_rows: usize,
}

// Each system's own columns, then those of a list made by hand: id, name, bank account, routing number.
fn own(system: &str) -> [&'static [&'static str]; 4] {
    match system {
        "quickbooks" => [
            &["vendor id"],
            &["vendor", "supplier", "name"],
            &["bank account number"],
            &["routing number"],
        ],
        "xero" => [
            &["accountnumber", "*accountnumber", "vendor id"],
            &["contactname", "*contactname", "name"],
            &["bankaccountnumber", "bank account number"],
            &["routing number"],
        ],
        _ => [
            &["vendor id"],
            &["name"],
            &["bank account number"],
            &["routing number"],
        ],
    }
}

fn usable_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:@/ -".contains(&b))
}

// A vendor list as a payables tool or the books export it, its header in its first rows.
pub fn read(bytes: &[u8], c: &Columns) -> Result<List, Error> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(refuse(format!(
            "it is over {} MB; split it",
            MAX_FILE_BYTES >> 20
        )));
    }
    let text =
        crate::check::utf8(bytes, "it is not UTF-8 text; save it as UTF-8").map_err(Error::Csv)?;
    let all = rows(text.strip_prefix('\u{feff}').unwrap_or(text))?;
    if all.is_empty() {
        return Err(refuse("the file has no rows"));
    }
    let [ids, names, accounts, routings] = own(c.system);
    let lower = |n: &str| n.trim().to_lowercase();
    let given = |named: Option<&str>| named.map(lower);
    let pick = |header: &[String], named: &Option<String>, list: &[&str]| {
        header.iter().position(|h| match named {
            Some(n) => lower(h) == *n,
            None => list.contains(&lower(h).as_str()),
        })
    };
    let (id_named, name_named) = (given(c.id), given(c.name));
    let at = all.iter().take(HEADER_ROWS).position(|(_, h)| {
        pick(h, &name_named, names).is_some()
            && (id_named.is_none() || pick(h, &id_named, ids).is_some())
    });
    let Some(at) = at else {
        let wanted = match (&name_named, &id_named) {
            (Some(n), Some(i)) => format!("\"{}\" and \"{}\"", mask(n), mask(i)),
            (Some(n), None) => format!("\"{}\"", mask(n)),
            (None, _) => names
                .iter()
                .map(|n| format!("\"{n}\""))
                .collect::<Vec<_>>()
                .join(" or "),
        };
        return Err(refuse(format!(
            "no row in its first {HEADER_ROWS} names the column {wanted}; name the column of vendor names with \
             --name and, if it has one, the column of vendor ids with --id, or give --system quickbooks or \
             --system xero for a list exported from those systems"
        )));
    };
    let header = &all[at].1;
    let (body, footer_rows) = footer(&all[at + 1..]);
    let find = |named: Option<&str>, list: &[&str]| -> Result<Option<usize>, Error> {
        match (pick(header, &given(named), list), named) {
            (None, Some(n)) => Err(refuse(format!(
                "column {:?} is not in the header on line {}; name a column the header has",
                mask(n),
                all[at].0
            ))),
            (found, _) => Ok(found),
        }
    };
    let name = pick(header, &name_named, names).expect("the header names the vendor column");
    let id = pick(header, &id_named, ids);
    let account = find(c.account, accounts)?;
    let routing = find(c.routing, routings)?;
    let tax = find(c.tax_id, TAX_IDS)?;
    // Xero's AccountNumber is often left empty, so unless named it keys a list only when every row has one.
    let id = id.filter(|&i| {
        id_named.is_some()
            || c.system != "xero"
            || body
                .iter()
                .filter(|(_, r)| filled(r))
                .all(|(_, r)| !r.get(i).is_none_or(|v| v.trim().is_empty()))
    });
    let out = vendors_of(body, name, id, [account, routing], tax)?;
    if out.is_empty() {
        return Err(refuse("the file has no vendors"));
    }
    Ok(List {
        vendors: out,
        key: id.map(|i| header[i].trim().to_owned()),
        title_rows: at,
        footer_rows,
    })
}

fn filled(row: &[String]) -> bool {
    !row.iter().all(|s| s.trim().is_empty())
}

// Each filled row a vendor, keyed by its id column or, with none, by its name.
fn vendors_of(
    body: &[(usize, Vec<String>)],
    name: usize,
    id: Option<usize>,
    [account, routing]: [Option<usize>; 2],
    tax: Option<usize>,
) -> Result<Vec<Vendor>, Error> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for (line, row) in body {
        if !filled(row) {
            continue;
        }
        if out.len() >= MAX_ROWS {
            return Err(refuse(format!("the file has more than {MAX_ROWS} vendors")));
        }
        if row.iter().any(|s| s.chars().count() > MAX_CELL) {
            return Err(refuse(format!(
                "line {line} has a cell over {MAX_CELL} characters"
            )));
        }
        let cell = |i: usize| row.get(i).map_or("", |s| s.trim());
        let vname: String = cell(name).chars().take(200).collect();
        let vid = match id {
            Some(i) if !usable_id(cell(i)) => {
                return Err(refuse(format!("line {line} has no usable vendor id")));
            }
            Some(i) => cell(i).to_owned(),
            None if vname.is_empty() || vname.len() > 128 => {
                return Err(refuse(format!(
                    "line {line} has no vendor name, which keys a list with no id column"
                )));
            }
            None => vname.clone(),
        };
        if !seen.insert(vid.clone()) {
            let what = if id.is_some() {
                "vendor id"
            } else {
                "vendor name, which keys a list with no id column"
            };
            return Err(refuse(format!("line {line} repeats a {what}")));
        }
        let number = account.map_or("", cell);
        let bank = (!number.is_empty())
            .then(|| bank_details(routing.map_or("", cell), number))
            .flatten();
        out.push(Vendor {
            id: vid,
            name: vname,
            bank,
            tax_id: tax.map(cell).filter(|t| !t.is_empty()).map(str::to_owned),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMNS: Columns = Columns {
        system: "other",
        id: None,
        name: None,
        account: None,
        routing: None,
        tax_id: None,
    };

    fn vendors(text: &str, c: &Columns) -> Vec<Vendor> {
        read(text.as_bytes(), c).unwrap().vendors
    }

    fn refused_by(text: &str, c: &Columns) -> String {
        match read(text.as_bytes(), c) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("read {text:?}"),
        }
    }

    fn refused(text: &str) -> String {
        refused_by(text, &COLUMNS)
    }

    #[test]
    fn a_vendor_list_reads_ids_names_and_normalised_bank_details() {
        let text = "\u{feff}Vendor ID,Name,Bank Account Number,Routing Number\r\n\
                    V-1,Northpeak Supply,0001234-5678,021000021\r\n,,,\r\nV-2,Acme 4410028871,,\r\n";
        let got = read(text.as_bytes(), &COLUMNS).unwrap();
        assert_eq!(got.key.as_deref(), Some("Vendor ID"));
        let got = got.vendors;
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0].bank,
            Some(("021000021".to_owned(), "12345678".to_owned()))
        );
        assert_eq!(got[1].name, "Acme 4410028871");
        assert!(got[1].bank.is_none());
        let taxed = "Vendor ID,Name,EIN\nV-1,Northpeak Supply,12-3456789\nV-2,Acme,\n";
        let got = vendors(taxed, &COLUMNS);
        assert_eq!(
            got.iter().map(|v| v.tax_id.as_deref()).collect::<Vec<_>>(),
            [Some("12-3456789"), None]
        );
    }

    #[test]
    fn a_vendor_list_footer_is_no_vendor_and_a_vendor_named_total_stays() {
        let text = "Vendor ID,Name\nV-1,Northpeak Supply\nV-2,Total Wine Supply\n\n\
                    Accrual basis Sunday, November 29, 2026 09:14 AM GMT-08:00\n";
        let got = read(text.as_bytes(), &COLUMNS).unwrap();
        assert_eq!(got.footer_rows, 1);
        assert_eq!(
            got.vendors
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            ["Northpeak Supply", "Total Wine Supply"]
        );
    }

    #[test]
    fn a_file_the_reader_cannot_trust_is_refused_whole() {
        let head = "Vendor ID,Name,Bank Account Number,Routing Number\n";
        assert!(refused("Payee,Bank Account Number\nx,1\n").contains("\"name\""));
        let named = Columns {
            account: Some("IBAN"),
            ..COLUMNS
        };
        assert!(refused_by("Vendor ID,Name\nV1,A\n", &named).contains("\"IBAN\""));
        assert!(
            vendors("Vendor ID,Name\nV1,A\n", &COLUMNS)[0]
                .bank
                .is_none()
        );
        assert!(refused(&format!("{head}V1,A,1,2\nV1,B,3,4\n")).contains("repeats"));
        assert!(refused(&format!("{head}V!,A,1,2\n")).contains("no usable vendor id"));
        assert!(refused(&format!("{head},A,1,2\n")).contains("no usable vendor id"));
        assert!(refused(&format!("{head}V1,{},1,2\n", "a".repeat(513))).contains("over 512"));
        let accented = format!("{head}V1,{},1,2\n", "\u{e9}".repeat(512));
        assert!(read(accented.as_bytes(), &COLUMNS).is_ok());
        assert!(refused(head).contains("no vendors"));
        assert!(matches!(read(&[0xff, 0xfe], &COLUMNS), Err(e) if e.to_string().contains("UTF-8")));
    }

    // Title rows above the header, no vendor id and no bank details, as a books vendor report is written.
    const BOOKS_LIST: &str = "Tidewater Goods Co.\nSupplier Roster\n\n\
        Vendor,Phone Numbers,Email,Full Name,Billing Address,Account #\n\
        Larchmont Twine,Phone: (555) 010-0300,ap@larch.invalid,Rui Invented,\"3 Invented Lane, Dover\",ACCT-55\n\
        Quillon Cartage,,,,,\n,,,,,\n\"Monday, Nov 30, 2026 08:01:44 AM GMT-08:00\",,,,,\n";

    #[test]
    fn a_books_vendor_export_reads_from_the_header_under_its_title_keyed_by_name() {
        let c = Columns {
            system: "quickbooks",
            ..COLUMNS
        };
        let got = read(BOOKS_LIST.as_bytes(), &c).unwrap();
        assert_eq!((got.key, got.title_rows, got.footer_rows), (None, 3, 1));
        assert_eq!(
            got.vendors
                .iter()
                .map(|v| (v.id.as_str(), v.name.as_str(), v.bank.is_some()))
                .collect::<Vec<_>>(),
            [
                ("Larchmont Twine", "Larchmont Twine", false),
                ("Quillon Cartage", "Quillon Cartage", false)
            ]
        );
        let repeated = BOOKS_LIST.replace("Quillon Cartage", "Larchmont Twine");
        assert!(refused_by(&repeated, &c).contains("repeats a vendor name"));
    }

    #[test]
    fn every_vendor_refusal_s_advice_reads_the_file_when_followed() {
        // No system named: the advice names --system and --name.
        let why = refused(BOOKS_LIST);
        assert!(
            why.contains("--system quickbooks") && why.contains("--name"),
            "{why}"
        );
        let by_system = Columns {
            system: "quickbooks",
            ..COLUMNS
        };
        assert_eq!(vendors(BOOKS_LIST, &by_system).len(), 2);
        let by_name = Columns {
            name: Some("Vendor"),
            ..COLUMNS
        };
        assert_eq!(vendors(BOOKS_LIST, &by_name).len(), 2);
        let wrong = Columns {
            account: Some("Bank"),
            ..by_system
        };
        assert!(refused_by(BOOKS_LIST, &wrong).contains("name a column the header has"));
        let right = Columns {
            account: Some("Account #"),
            ..by_system
        };
        assert_eq!(vendors(BOOKS_LIST, &right).len(), 2);
    }

    #[test]
    fn a_xero_contacts_export_reads_its_own_columns_with_no_options() {
        let text = "ContactName,AccountNumber,EmailAddress,TaxNumber,BankAccountName,BankAccountNumber,IsSupplier\n\
            Larchmont Twine,,a@larch.invalid,,Larchmont Twine,021000021 4400917,Yes\n\
            Quillon Cartage,C-7,,98-7654321,,,Yes\n";
        let c = Columns {
            system: "xero",
            ..COLUMNS
        };
        let got = read(text.as_bytes(), &c).unwrap();
        // AccountNumber is empty on one row, so the name keys every vendor.
        assert_eq!(got.key, None);
        let v = &got.vendors;
        assert_eq!(
            (v[0].id.as_str(), v[1].id.as_str()),
            ("Larchmont Twine", "Quillon Cartage")
        );
        assert_eq!(
            v[0].bank.as_ref().map(|b| b.1.as_str()),
            Some("210000214400917")
        );
        assert_eq!(v[1].tax_id.as_deref(), Some("98-7654321"));
        let numbered = text.replace("Larchmont Twine,,", "Larchmont Twine,C-6,");
        let got = read(numbered.as_bytes(), &c).unwrap();
        assert_eq!(got.key.as_deref(), Some("AccountNumber"));
        assert_eq!(got.vendors[0].id, "C-6");
    }
}
