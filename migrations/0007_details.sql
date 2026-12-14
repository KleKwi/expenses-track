-- Do not infer merchants from legacy notes or replace unknown times with midnight.
ALTER TABLE entries ADD COLUMN merchant TEXT CHECK(merchant IS NULL OR length(trim(merchant))>0);
ALTER TABLE entries ADD COLUMN occurred_time TEXT CHECK(occurred_time IS NULL OR
 (length(occurred_time)=8 AND occurred_time GLOB '[0-2][0-9]:[0-5][0-9]:[0-5][0-9]' AND occurred_time<'24:00:00' AND instr(occurred_time,char(0))=0));
ALTER TABLE import_rows ADD COLUMN merchant TEXT CHECK(merchant IS NULL OR length(trim(merchant))>0);
ALTER TABLE import_rows ADD COLUMN occurred_time TEXT CHECK(occurred_time IS NULL OR
 (length(occurred_time)=8 AND occurred_time GLOB '[0-2][0-9]:[0-5][0-9]:[0-5][0-9]' AND occurred_time<'24:00:00' AND instr(occurred_time,char(0))=0));
PRAGMA user_version=7;
