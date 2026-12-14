-- No digest can be reconstructed from legacy snapshots.
ALTER TABLE import_batches ADD COLUMN file_digest BLOB CHECK(file_digest IS NULL OR length(file_digest)=32);
CREATE UNIQUE INDEX import_file_digest ON import_batches(file_digest) WHERE file_digest IS NOT NULL;
PRAGMA user_version=5;
