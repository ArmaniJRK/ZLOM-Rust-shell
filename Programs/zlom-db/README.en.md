# ZLOM-DB — local database

[Polski](README.md)

Local database for the ZLOM environment: key-value pairs and
tables/collections inside per-application namespaces, global and
per-namespace config, a service registry, and an operation history
log. Rust core plus a MOULD core beside it (as in SWAPSRV):
`zlom-db mould check|info|emit|run file.mould`. Zero dependencies
beyond the in-repo `mould` and `translations` crates.

The database is a single file `~/.zlom-db/db.rdza` (own format: a JSON
envelope `{"format":"zlom-db","version":1,...}`), mode 0600, directory
0700. Override the path with `--db FILE` or `ZLOM_DB_PATH`, the
namespace with `--ns NAME` or `ZLOM_DB_NS` (default `default`).

## Usage

    cd Programs/zlom-db && cargo build --release
    zlom-db set colour green
    zlom-db get colour
    zlom-db list [prefix]
    zlom-db search pattern
    zlom-db delete colour
    zlom-db --ns my-app set token abc        # separate app namespace
    zlom-db ns list|create NAME|delete NAME

    zlom-db table insert users armani role=root city=Rypin
    zlom-db table get users armani
    zlom-db table list [users]
    zlom-db table search users root
    zlom-db table delete users armani

    zlom-db config set theme dark            # global config
    zlom-db --ns my-app config set theme light
    zlom-db config get|delete|list

    zlom-db service register swapsrv 127.0.0.1:7421 module server
    zlom-db service list|get swapsrv|remove swapsrv

    zlom-db history [count]                  # operation log (last 1000)
    zlom-db stats
    zlom-db --json get colour                # JSON output: {"ok":true,"result":...}

## Transactions, backup, export/import

Every mutation is one transaction: file lock (`db.rdza.lock`, taken
over when stale after 30 s), load, mutate, atomic write (0600 temp
file + fsync + rename). An error means rollback; the file is
untouched. Many operations at once:

    zlom-db tx ops.txt          # or tx - (stdin); all or nothing
    # set key value
    # delete key
    # config set key value
    # table insert table id field=value
    # service register name address description

    zlom-db export [file.json]        # no file: stdout
    zlom-db import file.json          # replace everything
    zlom-db import file.json --merge  # merge (import wins on conflict)
    zlom-db backup [file]             # default backup-<unix>.json next to the db
    zlom-db restore file.json         # = import with replace

## MOULD core

    zlom-db mould check examples/baza.mould
    zlom-db mould info examples/baza.mould
    zlom-db mould emit examples/baza.mould   # generated Rust
    zlom-db mould run examples/baza.mould    # rustc compile + run

## Limits and rules

- Namespace/table/service names: letters, digits, `_`, `-`, `.` (no `/`).
- Keys up to 512 bytes, values up to 1 MiB, db/import file up to 64 MiB.
- History keeps the last 1000 operations (unix time, operation,
  namespace, detail); values are never written to history.
- The whole database is loaded into memory — this is a local store for
  ZLOM applications, not an SQL server. No encryption: 0600/0700
  permissions are the protection.

Man page: `man/zlom-db.1`. Tests: `cargo test`.
