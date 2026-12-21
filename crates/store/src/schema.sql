PRAGMA foreign_keys = ON;
PRAGMA trusted_schema = OFF;
PRAGMA synchronous = FULL;
PRAGMA temp_store = MEMORY;
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    charter BLOB NOT NULL,
    view BLOB NOT NULL,
    heads BLOB NOT NULL,
    pending INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS events (
    project TEXT NOT NULL REFERENCES projects(id),
    id TEXT NOT NULL,
    epoch INTEGER NOT NULL, author TEXT NOT NULL, seq INTEGER NOT NULL,
    lamport INTEGER NOT NULL, payload BLOB NOT NULL,
    PRIMARY KEY(project,id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS events_clock ON events(project,epoch,lamport,id);
CREATE INDEX IF NOT EXISTS events_author ON events(project,epoch,author,seq);
CREATE TABLE IF NOT EXISTS objects (
    project TEXT NOT NULL REFERENCES projects(id),
    id TEXT NOT NULL, packet BLOB NOT NULL, PRIMARY KEY(project,id)
) WITHOUT ROWID;
-- Sealed chunks count against the quota immediately. Until the entire
-- snapshot and its signed event commit, the chunks have no public lookup.
CREATE TABLE IF NOT EXISTS snapshot_staging (
    project TEXT NOT NULL, id TEXT NOT NULL, batch TEXT NOT NULL,
    PRIMARY KEY(project,id),
    FOREIGN KEY(project,id) REFERENCES objects(project,id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS staging_by_batch ON snapshot_staging(batch);
CREATE VIEW IF NOT EXISTS available_objects AS
    SELECT project,id,packet FROM objects o
    WHERE NOT EXISTS (
        SELECT 1 FROM snapshot_staging s WHERE s.project=o.project AND s.id=o.id
    );
CREATE TABLE IF NOT EXISTS local (id TEXT PRIMARY KEY, data BLOB NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS memory USING fts5(project UNINDEXED,id UNINDEXED,title,body,tokenize='unicode61 remove_diacritics 2');
-- The user version advances after the Rust migration transaction completes.
-- Count ciphertext (including per-object authentication data), not plaintext.
CREATE TABLE IF NOT EXISTS object_usage (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1), used INTEGER NOT NULL CHECK(used>=0)
);
INSERT INTO object_usage(singleton,used)
  SELECT 1,COALESCE(SUM(length(packet)),0) FROM objects
  HAVING NOT EXISTS(SELECT 1 FROM object_usage);
CREATE TRIGGER IF NOT EXISTS count_packet AFTER INSERT ON objects
BEGIN
    UPDATE object_usage SET used=used+length(NEW.packet);
END;
CREATE TRIGGER IF NOT EXISTS forget_packet AFTER DELETE ON objects
BEGIN
    UPDATE object_usage SET used=used-length(OLD.packet);
END;

-- Local counters contain no prompts or output. Keep one row per activity
-- and model identity, regardless of the number of turns or worker restarts.
CREATE TABLE IF NOT EXISTS model_usage (
    project TEXT NOT NULL REFERENCES projects(id),
    agent TEXT NOT NULL, activity TEXT NOT NULL, data BLOB NOT NULL,
    PRIMARY KEY(project,agent,activity)
) WITHOUT ROWID;
-- Settlement history never travels through a signed project event.
CREATE TABLE IF NOT EXISTS billing_history (
    id INTEGER PRIMARY KEY,
    account TEXT NOT NULL, at INTEGER NOT NULL, action TEXT NOT NULL, detail BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS billing_account ON billing_history(account,id);

-- Verified registry archives remain local. They share the ciphertext budget
-- with project objects but cannot enter the synchronization object inventory.
CREATE TABLE IF NOT EXISTS packages (
    checksum TEXT PRIMARY KEY, metadata BLOB NOT NULL, archive BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS package_refs (
    project TEXT NOT NULL REFERENCES projects(id),
    checksum TEXT NOT NULL REFERENCES packages(checksum),
    PRIMARY KEY(project,checksum)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS package_users ON package_refs(checksum);
CREATE TRIGGER IF NOT EXISTS count_package AFTER INSERT ON packages
BEGIN
    UPDATE object_usage SET used=used+length(NEW.metadata)+length(NEW.archive);
END;
CREATE TRIGGER IF NOT EXISTS forget_package AFTER DELETE ON packages
BEGIN
    UPDATE object_usage SET used=used-length(OLD.metadata)-length(OLD.archive);
END;
