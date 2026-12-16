-- NULL means the posted category matches the source (including all legacy rows).
ALTER TABLE import_rows ADD COLUMN source_category TEXT
    CHECK (source_category IS NULL OR (entry_id IS NOT NULL AND category IS NOT NULL AND length(trim(source_category)) > 0 AND source_category <> category));
PRAGMA user_version = 9;
