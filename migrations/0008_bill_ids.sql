-- Receipts refer to stable IDs, not mutable or permanently removed transactions.
CREATE TABLE bill_ids(id TEXT PRIMARY KEY) STRICT;
INSERT INTO bill_ids SELECT id FROM entries;
CREATE TRIGGER reserve_bill_id BEFORE INSERT ON entries BEGIN
 INSERT INTO bill_ids VALUES(NEW.id);
END;
ALTER TABLE operations RENAME TO old_operations;
CREATE TABLE operations(operation_id TEXT PRIMARY KEY CHECK(length(trim(operation_id))>0), result_id TEXT NOT NULL UNIQUE REFERENCES bill_ids(id), committed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP) STRICT;
INSERT INTO operations SELECT * FROM old_operations;
DROP TABLE old_operations;
DROP INDEX ledger_v1_identity;
ALTER TABLE import_rows RENAME TO import_rows_v3;
CREATE TABLE import_rows(
 batch_id TEXT NOT NULL REFERENCES import_batches(id),
 source_line INTEGER NOT NULL CHECK(source_line>0),
 entry_id TEXT UNIQUE REFERENCES bill_ids(id),
 reason TEXT NOT NULL,
 account TEXT NOT NULL, external_id TEXT NOT NULL,
 kind TEXT, amount_fen INTEGER, occurred_day TEXT, category TEXT, note TEXT,
 original_account TEXT, original_external_id TEXT,
 merchant TEXT CHECK(merchant IS NULL OR length(trim(merchant))>0),
 occurred_time TEXT CHECK(occurred_time IS NULL OR
 (length(occurred_time)=8 AND occurred_time GLOB '[0-2][0-9]:[0-5][0-9]:[0-5][0-9]' AND occurred_time<'24:00:00' AND instr(occurred_time,char(0))=0)),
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
INSERT INTO import_rows SELECT * FROM import_rows_v3;
DROP TABLE import_rows_v3;
PRAGMA user_version=8;
