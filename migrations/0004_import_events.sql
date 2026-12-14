DROP INDEX ledger_v1_identity;
ALTER TABLE import_rows RENAME TO import_rows_v3;
CREATE TABLE import_rows(
 batch_id TEXT NOT NULL REFERENCES import_batches(id),
 source_line INTEGER NOT NULL CHECK(source_line>0),
 entry_id TEXT UNIQUE REFERENCES entries(id),
 reason TEXT NOT NULL,
 account TEXT NOT NULL, external_id TEXT NOT NULL,
 kind TEXT, amount_fen INTEGER, occurred_day TEXT, category TEXT, note TEXT,
 original_account TEXT, original_external_id TEXT,
 CHECK((original_account IS NULL AND original_external_id IS NULL) OR
       (entry_id IS NOT NULL AND kind IS 'refund' AND original_account IS NOT NULL AND length(original_account)>0 AND original_external_id IS NOT NULL AND length(original_external_id)>0)),
 PRIMARY KEY(batch_id,source_line),
 CHECK((entry_id IS NULL AND length(reason)>0) OR
       (entry_id IS NOT NULL AND reason='' AND kind IS NOT NULL AND kind IN ('income','expense','refund','transfer')
        AND amount_fen IS NOT NULL AND amount_fen>0 AND occurred_day IS NOT NULL
        AND category IS NOT NULL AND note IS NOT NULL))
) STRICT;
CREATE UNIQUE INDEX ledger_v1_identity ON import_rows(account,external_id)
 WHERE entry_id IS NOT NULL AND account<>'' AND external_id<>'';
INSERT INTO import_rows SELECT *,NULL,NULL FROM import_rows_v3;
DROP TABLE import_rows_v3;
PRAGMA user_version=4;
