CREATE TABLE import_batches(
 id TEXT PRIMARY KEY CHECK(length(id)>0),
 template TEXT NOT NULL CHECK(template='ledger-v1'),
 base_revision INTEGER NOT NULL CHECK(base_revision>=0),
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
) STRICT;
-- Original values remain independent of later edits and soft deletion.
CREATE TABLE import_rows(
 batch_id TEXT NOT NULL REFERENCES import_batches(id),
 source_line INTEGER NOT NULL CHECK(source_line>0),
 entry_id TEXT UNIQUE REFERENCES entries(id),
 reason TEXT NOT NULL,
 account TEXT NOT NULL, external_id TEXT NOT NULL,
 kind TEXT, amount_fen INTEGER, occurred_day TEXT, category TEXT, note TEXT,
 PRIMARY KEY(batch_id,source_line),
 CHECK((entry_id IS NULL AND length(reason)>0) OR
       (entry_id IS NOT NULL AND reason='' AND kind IS NOT NULL AND kind IN ('income','expense')
        AND amount_fen IS NOT NULL AND amount_fen>0 AND occurred_day IS NOT NULL
        AND category IS NOT NULL AND note IS NOT NULL))
) STRICT;
CREATE UNIQUE INDEX ledger_v1_identity ON import_rows(account,external_id)
 WHERE entry_id IS NOT NULL AND account<>'' AND external_id<>'';
PRAGMA user_version=2;
