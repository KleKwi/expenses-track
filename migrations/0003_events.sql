-- Run with foreign_keys OFF outside the migration transaction; check all FKs before commit.
CREATE TABLE entries_v3(
 id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('income','expense','refund','transfer')),
 amount_fen INTEGER NOT NULL CHECK(amount_fen>0),
 occurred_day TEXT NOT NULL CHECK(occurred_day GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' AND occurred_day>='0001-01-01' AND date(occurred_day,'+0 days') IS occurred_day),
 category_id TEXT, note TEXT NOT NULL, origin TEXT NOT NULL DEFAULT 'manual',
 version INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, deleted_at TEXT,
 original_id TEXT REFERENCES entries_v3(id),
 category_direction TEXT GENERATED ALWAYS AS (CASE WHEN kind='income' THEN 'income' ELSE 'expense' END) VIRTUAL,
 CHECK(category_id IS NOT NULL OR kind='transfer'),
 CHECK(original_id IS NULL OR kind='refund'),
 FOREIGN KEY(category_id,category_direction) REFERENCES categories(id,direction)
) STRICT;
INSERT INTO entries_v3(id,kind,amount_fen,occurred_day,category_id,note,origin,version,created_at,updated_at,deleted_at)
 SELECT id,kind,amount_fen,occurred_day,category_id,note,origin,version,created_at,updated_at,deleted_at FROM entries;
DROP TABLE entries;
ALTER TABLE entries_v3 RENAME TO entries;
CREATE INDEX recent_entries ON entries(occurred_day DESC,id DESC) WHERE deleted_at IS NULL;
CREATE INDEX linked_refunds ON entries(original_id) WHERE deleted_at IS NULL AND original_id IS NOT NULL;
CREATE TRIGGER guard_refund_insert BEFORE INSERT ON entries
WHEN NEW.original_id IS NOT NULL AND NEW.deleted_at IS NULL
BEGIN
 SELECT RAISE(ABORT,'退款须关联有效的同分类支出且累计不超过原金额')
 WHERE NOT EXISTS (
  SELECT 1 FROM entries p WHERE p.id=NEW.original_id AND p.id<>NEW.id
   AND p.kind='expense' AND p.deleted_at IS NULL AND p.category_id=NEW.category_id
   AND p.amount_fen-NEW.amount_fen >= (SELECT coalesce(sum(amount_fen),0) FROM entries
    WHERE original_id=p.id AND deleted_at IS NULL)
 );
END;
CREATE TRIGGER guard_refund_update BEFORE UPDATE ON entries
WHEN NEW.original_id IS NOT NULL AND NEW.deleted_at IS NULL
BEGIN
 SELECT RAISE(ABORT,'退款须关联有效的同分类支出且累计不超过原金额')
 WHERE NOT EXISTS (
  SELECT 1 FROM entries p WHERE p.id=NEW.original_id AND p.id<>NEW.id
   AND p.kind='expense' AND p.deleted_at IS NULL AND p.category_id=NEW.category_id
   AND p.amount_fen-NEW.amount_fen >= (SELECT coalesce(sum(amount_fen),0) FROM entries
    WHERE original_id=p.id AND deleted_at IS NULL AND id<>OLD.id)
 );
END;
CREATE TRIGGER guard_purchase BEFORE UPDATE ON entries
WHEN EXISTS (SELECT 1 FROM entries WHERE original_id=OLD.id AND deleted_at IS NULL)
BEGIN
 SELECT RAISE(ABORT,'请先处理关联退款') WHERE NEW.deleted_at IS NOT NULL OR NEW.kind<>'expense'
  OR NEW.category_id IS NOT OLD.category_id OR NEW.id<>OLD.id
  OR NEW.amount_fen < (SELECT sum(amount_fen) FROM entries WHERE original_id=OLD.id AND deleted_at IS NULL);
END;
PRAGMA user_version=3;
