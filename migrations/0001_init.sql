-- migrations/0001_init.sql
-- D-11 initial schema (v1): sessions / laps / stints / pit_stops.
--
-- Applied by src/store/schema.rs when PRAGMA user_version is below 1; the
-- runner wraps this file in one transaction and stamps user_version itself
-- (also set here so the file stays standalone when applied manually through
-- the sqlite3 CLI). Contract refs: D-11 schema, R-07 store rules, PORT.md
-- store row (WAL pragma + the four indexes below).

CREATE TABLE IF NOT EXISTS sessions (
    id         INTEGER PRIMARY KEY,            -- rowid alias
    uuid       TEXT    NOT NULL UNIQUE,        -- UUIDv4-shaped id (store::sessions)
    track      TEXT    NOT NULL,
    car        TEXT    NOT NULL,
    type       TEXT    NOT NULL CHECK (type IN ('practice', 'qualifying', 'race')),
    started_at INTEGER NOT NULL,               -- epoch milliseconds
    ended_at   INTEGER                         -- epoch milliseconds; NULL while open
);

CREATE TABLE IF NOT EXISTS laps (
    id           INTEGER PRIMARY KEY,          -- rowid alias
    session_id   INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    lap_number   INTEGER NOT NULL DEFAULT 0 CHECK (lap_number >= 0), -- 1-based; 0 = unknown (v1 parity)
    lap_time_s   REAL,                         -- NULL = missing/invalid time (v1 parity)
    fuel_start_l REAL,                         -- litres at lap start
    fuel_end_l   REAL,                         -- litres at lap end
    tyre_age     INTEGER NOT NULL DEFAULT 0 CHECK (tyre_age >= 0), -- laps since the set went on
    compound     TEXT,                         -- raw sim compound string (v1 parity)
    wear_fl      REAL NOT NULL DEFAULT 0,      -- tread fraction, 1.0 = new (D-10)
    wear_fr      REAL NOT NULL DEFAULT 0,
    wear_rl      REAL NOT NULL DEFAULT 0,
    wear_rr      REAL NOT NULL DEFAULT 0,
    temp_fl      REAL NOT NULL DEFAULT 0,      -- tyre core temperature, Celsius
    temp_fr      REAL NOT NULL DEFAULT 0,
    temp_rl      REAL NOT NULL DEFAULT 0,
    temp_rr      REAL NOT NULL DEFAULT 0,
    damper_fl    REAL NOT NULL DEFAULT 0,      -- damper deflection, sim passthrough (D-10)
    damper_fr    REAL NOT NULL DEFAULT 0,
    damper_rl    REAL NOT NULL DEFAULT 0,
    damper_rr    REAL NOT NULL DEFAULT 0,
    sector_times TEXT NOT NULL DEFAULT '{}',   -- JSON TEXT: {s1, s2, s3, ms?, speed?} (D-11)
    valid        INTEGER NOT NULL CHECK (valid IN (0, 1)),       -- D-12 validity flag
    is_deleted   INTEGER NOT NULL DEFAULT 0 CHECK (is_deleted IN (0, 1)) -- soft delete (R-07)
);

CREATE TABLE IF NOT EXISTS stints (
    id         INTEGER PRIMARY KEY,            -- rowid alias
    session_id INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    number     INTEGER NOT NULL CHECK (number >= 1),    -- 1-based stint index
    compound   TEXT    NOT NULL,
    start_lap  INTEGER NOT NULL CHECK (start_lap >= 1), -- 1-based, inclusive
    end_lap    INTEGER NOT NULL CHECK (end_lap >= 1)    -- 1-based, inclusive
);

CREATE TABLE IF NOT EXISTS pit_stops (
    id         INTEGER PRIMARY KEY,            -- rowid alias
    session_id INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    lap        INTEGER NOT NULL CHECK (lap >= 1),       -- 1-based lap carrying the stop
    duration_s REAL    NOT NULL,               -- stationary time in the box
    loss_s     REAL    NOT NULL                -- total lap-time loss vs a clean lap
);

-- PORT.md store row: exactly these four contract indexes.
CREATE INDEX IF NOT EXISTS idx_laps_session_lap ON laps (session_id, lap_number);
CREATE INDEX IF NOT EXISTS idx_laps_lap_time    ON laps (lap_time_s);
CREATE INDEX IF NOT EXISTS idx_laps_is_deleted  ON laps (is_deleted);
CREATE INDEX IF NOT EXISTS idx_laps_compound    ON laps (compound);

PRAGMA user_version = 1;
