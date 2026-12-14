-- Earlier batches share a placeholder template; never infer their format from account names.
ALTER TABLE import_batches ADD COLUMN statement_format TEXT
 CHECK (statement_format IN ('ledger-v1','export-v1','export-v2','alipay','wechat'));
PRAGMA user_version=6;
