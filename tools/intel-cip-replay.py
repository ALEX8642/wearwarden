"""Save the rows of a copied Intel CIP database again, in batches of different sizes, and count the bytes written.

usage (Linux or WSL, Python 3): python3 intel-cip-replay.py copy.db
See docs/intel-cip-runbook.md. The copy is only read; the test database is temporary.
"""
import os
import sqlite3
import sys
import tempfile
from pathlib import Path

KINDS = ("DOUBLE", "STRING", "ULL", "LL")
# name, how much of "2026-12-27 13:33:08.400" the rows of one batch share
BATCHES = (("each moment", 23), ("each second", 19), ("each minute", 16), ("each 10 minutes", 15), ("each hour", 13))


def bytes_written():
    for line in Path("/proc/self/io").read_text().splitlines():
        if line.startswith("wchar:"):
            return int(line.split()[1])


def replay(path, schema, rows, batch):
    db = sqlite3.connect(path, isolation_level=None)
    # The settings that write least: no journal file, as we saw with Intel's service.
    db.execute("PRAGMA page_size=4096")
    db.execute("PRAGMA journal_mode=MEMORY")
    db.execute("PRAGMA synchronous=OFF")
    for sql in schema:
        db.execute(sql)
    before, last, saves = bytes_written(), None, 1
    db.execute("BEGIN")
    for number, (time, kind, _, row) in enumerate(rows):
        key = batch(number, time)
        if last is not None and key != last:
            db.execute("COMMIT")
            db.execute("BEGIN")
            saves += 1
        last = key
        db.execute(f"INSERT INTO COUNTERS_{kind}_TIME_DATA VALUES(?,?,?,?)", row)
    db.execute("COMMIT")
    db.close()
    return saves, bytes_written() - before


def main():
    source = sqlite3.connect(f"{Path(sys.argv[1]).resolve().as_uri()}?mode=ro&immutable=1", uri=True)
    schema = [s for (s,) in source.execute("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL")]
    rows = [
        (row[0], kind, number, row)
        for kind in KINDS
        for number, row in enumerate(source.execute(f"SELECT * FROM COUNTERS_{kind}_TIME_DATA ORDER BY rowid"))
    ]
    rows.sort(key=lambda r: r[:3])
    print(f"{len(rows)} rows")
    tests = [("each row", lambda number, time: number)]
    tests += [(name, lambda number, time, n=n: time[:n]) for name, n in BATCHES]
    for name, batch in tests:
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "replay.db")
            saves, written = replay(path, schema, rows, batch)
            size = os.path.getsize(path)
        print(f"{name:16} {saves:7} saves {written / 1e6:8.1f} MB written into {size / 1e6:.1f} MB ({written / size:.1f}x)")


if __name__ == "__main__":
    main()
