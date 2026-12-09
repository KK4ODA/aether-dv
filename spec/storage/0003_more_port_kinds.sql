-- SPDX-License-Identifier: GPL-3.0-or-later
-- 0003: port kinds beyond D-STAR radios and ratflectors (design note 14):
-- packet radio through a sound modem or TNC, a data modem through RPMI,
-- and a text modem (MT63). New path kinds name how a station was heard
-- and how a message went: rf_packet (AX.25), rf_link (a modem's own
-- connection), rf_text (one-way text).
--
-- SQLite cannot change a CHECK constraint in place, so the three tables
-- are rebuilt (the "generalized ALTER TABLE procedure"). The store runs
-- migrations with foreign keys off and checks them before committing.

CREATE TABLE ports_new (
    id            TEXT PRIMARY KEY,
    kind          TEXT NOT NULL CHECK (kind IN ('radio_serial','radio_bt','ratflector','sim','radio_packet','modem_rpmi','modem_text')),
    name          TEXT NOT NULL UNIQUE,
    enabled       INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    profile_id    TEXT,
    device_ident  TEXT,
    config        TEXT NOT NULL CHECK (json_valid(config)),
    mode_policy   TEXT NOT NULL DEFAULT 'slow' CHECK (mode_policy IN ('slow','fast','auto')),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    CHECK ((kind IN ('radio_serial','radio_bt')) = (profile_id IS NOT NULL))
) STRICT;
INSERT INTO ports_new SELECT id, kind, name, enabled, profile_id, device_ident, config, mode_policy, created_at, updated_at FROM ports;
DROP TABLE ports;
ALTER TABLE ports_new RENAME TO ports;

CREATE TABLE station_paths_new (
    callsign    TEXT NOT NULL REFERENCES stations(callsign) ON DELETE CASCADE,
    port_id     TEXT NOT NULL REFERENCES ports(id) ON DELETE CASCADE,
    path_kind   TEXT NOT NULL CHECK (path_kind IN ('rf_slow','rf_fast','rf_unknown','internet','rf_packet','rf_link','rf_text')),
    last_heard  INTEGER NOT NULL,
    frames      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (callsign, port_id, path_kind)
) STRICT;
INSERT INTO station_paths_new SELECT callsign, port_id, path_kind, last_heard, frames FROM station_paths;
DROP TABLE station_paths;
ALTER TABLE station_paths_new RENAME TO station_paths;

-- The trigger on messages names message_events; it goes while the table
-- is rebuilt and comes back unchanged.
DROP TRIGGER messages_delivered_needs_evidence;
CREATE TABLE message_events_new (
    id          INTEGER PRIMARY KEY,
    message_id  TEXT NOT NULL REFERENCES messages(id) ON DELETE RESTRICT,
    at          INTEGER NOT NULL,
    state       TEXT NOT NULL,
    hop         TEXT,
    port_id     TEXT,
    path_kind   TEXT CHECK (path_kind IS NULL OR path_kind IN ('rf_slow','rf_fast','internet','rf_packet','rf_link','rf_text')),
    evidence    TEXT CHECK (evidence IS NULL OR evidence IN ('tcp_accepted','arq_ack','alp_complete','receipt','operator','none')),
    detail      TEXT CHECK (detail IS NULL OR json_valid(detail))
) STRICT;
INSERT INTO message_events_new SELECT id, message_id, at, state, hop, port_id, path_kind, evidence, detail FROM message_events;
DROP TABLE message_events;
ALTER TABLE message_events_new RENAME TO message_events;
CREATE INDEX message_events_by_msg ON message_events(message_id, at);
CREATE TRIGGER message_events_no_update BEFORE UPDATE ON message_events
BEGIN SELECT RAISE(ABORT, 'message_events is append-only'); END;
CREATE TRIGGER message_events_no_delete BEFORE DELETE ON message_events
BEGIN SELECT RAISE(ABORT, 'message_events is append-only'); END;
CREATE TRIGGER messages_delivered_needs_evidence BEFORE UPDATE OF state ON messages
WHEN NEW.state = 'delivered' AND NOT EXISTS (
    SELECT 1 FROM message_events e
    WHERE e.message_id = NEW.id AND e.evidence IN ('alp_complete','receipt'))
BEGIN SELECT RAISE(ABORT, 'delivered requires alp_complete or receipt evidence'); END;

INSERT INTO schema_migrations(version, applied_at, description)
VALUES (3, CAST(strftime('%s','now') AS INTEGER) * 1000, 'packet, RPMI and text port kinds');
