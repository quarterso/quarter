# SPDX-License-Identifier: Apache-2.0
"""Synthetic Pulley exports for tests and the demo. Every name, number and document here is invented."""
import struct
import zipfile
from pathlib import Path

GRANTED = ("Holder,Security,Class,Shares,Grant date,Vesting start\n"
           "Ada Example,ES-1,Common,400000,2025-01-10,2025-01-10\n"
           "Bo Sample,OP-1,Option,50000,2025-03-01,2025-03-01\n")
VESTING = ("Holder,Security,Cliff,Vested,Unvested\n"
           "Bo Sample,OP-1,2026-03-01,12500,37500\n")
EXERCISED = "Holder,Security,Exercised shares,Exercise date\nBo Sample,OP-1,1000,2026-10-01\n"
CANCELLED = "Holder,Security,Cancelled shares,Date\nCy Placeholder,OP-2,20000,2026-06-30\n"


def xlsx(path: Path, rows: list[list[str]]) -> None:
    """A minimal valid Excel workbook with one sheet of inline-string cells."""
    def cell(v):
        return f'<c t="inlineStr"><is><t>{v}</t></is></c>'
    sheet = ('<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/'
             'spreadsheetml/2006/main"><sheetData>'
             + "".join(f'<row r="{i}">{"".join(cell(v) for v in r)}</row>' for i, r in enumerate(rows, start=1))
             + "</sheetData></worksheet>")
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("[Content_Types].xml", '<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/'
                                          'package/2006/content-types"/>')
        z.writestr("xl/workbook.xml", '<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/'
                                      'spreadsheetml/2006/main"><sheets><sheet name="Cap Table" sheetId="1"/>'
                                      '</sheets></workbook>')
        z.writestr("xl/worksheets/sheet1.xml", sheet)


def complete(folder: Path) -> Path:
    """A folder with all seven exports, each opening."""
    folder.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(folder / "data-room.zip", "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("Board consents/2025-01-10 initial consent.pdf", b"%PDF-1.4 invented consent")
        z.writestr("Stock purchase agreements/Ada Example SPA.pdf", b"%PDF-1.4 invented agreement")
    xlsx(folder / "cap-table-all-time.xlsx", [["Holder", "Class", "Shares"], ["Ada Example", "Common", "400000"],
                                              ["Option pool", "Option", "100000"]])
    with zipfile.ZipFile(folder / "share-certificates.zip", "w", zipfile.ZIP_STORED) as z:
        z.writestr("CS-1 Ada Example.pdf", b"%PDF-1.4 invented certificate")
    (folder / "Granted Securities Report.csv").write_text(GRANTED)
    (folder / "Vesting Details Report.csv").write_text(VESTING)
    xlsx(folder / "Exercised Options Report.xlsx", [r.split(",") for r in EXERCISED.strip().split("\n")])
    (folder / "Cancelled Securities Report.csv").write_text(CANCELLED)
    return folder


def damage_member(path: Path) -> None:
    """Rewrite one stored member's bytes so its CRC no longer matches (the archive's index still reads)."""
    with zipfile.ZipFile(path) as z:
        info = z.infolist()[0]
    data = bytearray(path.read_bytes())
    name_len, extra_len = struct.unpack("<HH", data[info.header_offset + 26:info.header_offset + 30])
    start = info.header_offset + 30 + name_len + extra_len
    data[start] ^= 0xFF
    path.write_bytes(bytes(data))


if __name__ == "__main__":
    # A sample folder for the demo: every export saved except two, and one that downloaded empty.
    import sys
    if len(sys.argv) != 2:
        sys.exit("usage: python3 -I tests/pulley_build.py NEW_FOLDER")
    target = Path(sys.argv[1])
    if target.exists():
        sys.exit(f"{target} already exists; give a new folder")
    d = complete(target)
    (d / "Vesting Details Report.csv").unlink()
    (d / "share-certificates.zip").unlink()
    (d / "cap-table-all-time.xlsx").write_bytes(b"")
    print(f"wrote a synthetic Pulley export folder with gaps: {d}")
