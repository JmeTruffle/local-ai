"""Writes the database v0.2.0 left in %APPDATA% (Windows build, upgrade checks).

    python -X utf8 -I scripts/ci/v020-appdata.py <data dir> <bonsai dir> <logs dir>

v0.2.0 (ccd8bc1) kept its data in %APPDATA%\\com.jmetruffle.localai. Instead of
building that release again in every run, this script makes the same database:
the schema from the migration files of v0.2.0, applied as its migration runner
did (WAL, one immediate transaction per file, PRAGMA user_version = index + 1),
plus the settings a user had chosen. The migration files are checked against
their git blob ids at ccd8bc1, so a changed file fails here instead of quietly
testing another schema.

The process ends without closing the database, like v0.2.0 stopped by the test:
the settings stay in the -wal file and the migration has to carry them over.
"""

import hashlib
import os
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# git rev-parse ccd8bc11096709d91d6db4cf3ee0a5fd4bc18f8f:src-tauri/migrations/<file>
V020_MIGRATIONS = {
    "0001_init.sql": "81a3b302f48370aefaa9e3cfe1f41fbcf8f3e7f8",
    "0002_runtime.sql": "76ea7c2c2d0317110a35a0cbddd4eb80c2d74ae8",
}


def git_blob_id(data: bytes) -> str:
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def main(data_dir: str, bonsai_dir: str, logs_dir: str) -> None:
    scripts = []
    for name, blob in V020_MIGRATIONS.items():
        data = (ROOT / "src-tauri" / "migrations" / name).read_bytes()
        if git_blob_id(data) != blob:
            sys.exit(f"{name} differs from v0.2.0 (blob {git_blob_id(data)}, expected {blob})")
        scripts.append(data.decode("utf-8"))

    os.makedirs(data_dir, exist_ok=True)
    path = os.path.join(data_dir, "local-ai.sqlite3")
    if os.path.exists(path):
        sys.exit(f"{path} already exists")
    db = sqlite3.connect(path, isolation_level=None)
    db.execute("PRAGMA foreign_keys = ON")
    if db.execute("PRAGMA journal_mode = WAL").fetchone()[0] != "wal":
        sys.exit("WAL not available")
    db.execute("PRAGMA synchronous = NORMAL")
    for version, sql in enumerate(scripts, start=1):
        db.executescript(f"BEGIN IMMEDIATE;\n{sql}\nPRAGMA user_version = {version};\nCOMMIT;")

    # What the user had chosen in v0.2.0.
    db.execute("PRAGMA wal_autocheckpoint = 0")
    db.executemany(
        "INSERT INTO settings (key, value) VALUES (?, ?)",
        [("theme", "dark"), ("runtime.install_dir", bonsai_dir), ("storage.logs_dir", logs_dir)],
    )
    print(f"v0.2.0 database at {path}, schema version {len(scripts)}")
    sys.stdout.flush()
    os._exit(0)  # no close, no checkpoint: the settings stay in local-ai.sqlite3-wal


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    main(*sys.argv[1:])
