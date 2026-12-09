-- SPDX-License-Identifier: GPL-3.0-or-later
-- 0002: end-to-end receipts for file transfers (ADR-0012). A sent file is
-- "delivered" once the station that stored it says so; the time and that
-- station are kept here. Messages keep theirs in message_events.
ALTER TABLE transfers ADD COLUMN receipt_at INTEGER;
ALTER TABLE transfers ADD COLUMN receipt_by TEXT;
CREATE INDEX transfers_by_sha ON transfers(sha256) WHERE sha256 IS NOT NULL;

INSERT INTO schema_migrations(version, applied_at, description)
VALUES (2, CAST(strftime('%s','now') AS INTEGER) * 1000, 'transfer receipts');
