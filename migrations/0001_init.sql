CREATE TABLE ledger_meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),revision INTEGER NOT NULL CHECK(revision>=0), currency TEXT NOT NULL CHECK(currency='CNY')) STRICT;
INSERT INTO ledger_meta VALUES(1,0,'CNY');
CREATE TABLE categories(
 id TEXT PRIMARY KEY, direction TEXT NOT NULL CHECK(direction IN ('income','expense')),
 name TEXT NOT NULL, normalized_name TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1 CHECK(active IN(0,1)),
 UNIQUE(direction, normalized_name), UNIQUE(id,direction)
) STRICT;
CREATE TABLE entries(
 id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('income','expense')),
 amount_fen INTEGER NOT NULL CHECK(amount_fen>0),
 occurred_day TEXT NOT NULL CHECK(occurred_day GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' AND occurred_day>='0001-01-01' AND date(occurred_day,'+0 days') IS occurred_day),
 category_id TEXT NOT NULL, note TEXT NOT NULL, origin TEXT NOT NULL DEFAULT 'manual',
 version INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, deleted_at TEXT,
 FOREIGN KEY(category_id,kind) REFERENCES categories(id,direction)
) STRICT;
CREATE INDEX recent_entries ON entries(occurred_day DESC,id DESC) WHERE deleted_at IS NULL;
CREATE TABLE operations(operation_id TEXT PRIMARY KEY CHECK(length(trim(operation_id))>0), result_id TEXT NOT NULL UNIQUE REFERENCES entries(id), committed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP) STRICT;
PRAGMA application_id=1163415635;
PRAGMA user_version=1;
