CREATE TABLE screenshots (
    -- AUTOINCREMENT: ids are never reused, so a cached thumbnail can never belong to another image.
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    file_path         TEXT    NOT NULL UNIQUE,
    filename          TEXT    NOT NULL,
    captured_at       INTEGER NOT NULL,            -- unix ms
    imported_at       INTEGER NOT NULL,            -- unix ms
    width             INTEGER NOT NULL DEFAULT 0,
    height            INTEGER NOT NULL DEFAULT 0,
    file_size         INTEGER NOT NULL,
    file_format       TEXT    NOT NULL,
    sha256            BLOB    NOT NULL,
    perceptual_hash   INTEGER,                     -- 64-bit DCT hash
    difference_hash   INTEGER,                     -- 64-bit gradient hash, confirms perceptual matches
    processing_status TEXT    NOT NULL DEFAULT 'pending'
                      CHECK (processing_status IN ('pending', 'ocr', 'done', 'failed')),
    processing_error  TEXT,
    managed           INTEGER NOT NULL,            -- 1: our copy in the storage folder, 0: referenced in place
    source_path       TEXT,                        -- where it was imported from
    source_mtime      INTEGER,
    ocr_text          TEXT                         -- last: long values spill to overflow pages
);

-- Gallery orderings. Each index covers sort key + filters, so paging never touches the table.
CREATE INDEX idx_shots_date ON screenshots (captured_at, id, file_format);
CREATE INDEX idx_shots_name ON screenshots (filename COLLATE NOCASE, id, captured_at, file_format);
CREATE INDEX idx_shots_size ON screenshots (file_size, id, captured_at, file_format);
CREATE INDEX idx_shots_imported ON screenshots (imported_at);
CREATE INDEX idx_shots_sha ON screenshots (sha256);
CREATE INDEX idx_shots_source ON screenshots (source_path) WHERE source_path IS NOT NULL;
CREATE INDEX idx_shots_hash ON screenshots (perceptual_hash, difference_hash, width, height)
    WHERE perceptual_hash IS NOT NULL;
CREATE INDEX idx_shots_queue ON screenshots (processing_status, id) WHERE processing_status <> 'done';

CREATE TABLE collections (
    id         INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    created_at INTEGER NOT NULL
);
CREATE TABLE tags (
    id   INTEGER PRIMARY KEY,
    name TEXT    NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE screenshot_collections (
    screenshot_id INTEGER NOT NULL REFERENCES screenshots (id) ON DELETE CASCADE,
    collection_id INTEGER NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    PRIMARY KEY (screenshot_id, collection_id)
) WITHOUT ROWID;
CREATE INDEX idx_sc_collection ON screenshot_collections (collection_id, screenshot_id);
CREATE TABLE screenshot_tags (
    screenshot_id INTEGER NOT NULL REFERENCES screenshots (id) ON DELETE CASCADE,
    tag_id        INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (screenshot_id, tag_id)
) WITHOUT ROWID;
CREATE INDEX idx_st_tag ON screenshot_tags (tag_id, screenshot_id);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

-- Files/folders whose import has not finished; re-queued on the next start.
CREATE TABLE pending_imports (path TEXT PRIMARY KEY) WITHOUT ROWID;

-- Sources of deleted screenshots, so watched folders do not bring them back.
CREATE TABLE forgotten_sources (
    source_path  TEXT PRIMARY KEY,
    source_mtime INTEGER
) WITHOUT ROWID;
CREATE TRIGGER shots_forget AFTER DELETE ON screenshots WHEN old.source_path IS NOT NULL BEGIN
    INSERT OR REPLACE INTO forgotten_sources VALUES (old.source_path, old.source_mtime);
END;

-- Full-text index. Contentless: the text itself already lives in the tables above.
CREATE VIRTUAL TABLE search USING fts5 (
    filename, ocr_text, tags, collections,
    content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '2 3'
);

-- The only place that knows how a search row is built. sv_index() is registered by db.rs and
-- appends the parts of camelCase words, so "exception" finds "NullPointerException".
CREATE VIEW search_source AS
SELECT s.id,
       sv_index(s.filename) AS filename,
       sv_index(s.ocr_text) AS ocr_text,
       (SELECT group_concat(t.name, ' ') FROM screenshot_tags st JOIN tags t ON t.id = st.tag_id
         WHERE st.screenshot_id = s.id) AS tags,
       (SELECT group_concat(c.name, ' ') FROM screenshot_collections sc JOIN collections c ON c.id = sc.collection_id
         WHERE sc.screenshot_id = s.id) AS collections
FROM screenshots s;

CREATE TRIGGER shots_ai AFTER INSERT ON screenshots BEGIN
    INSERT INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id = new.id;
END;
CREATE TRIGGER shots_au AFTER UPDATE OF filename, ocr_text ON screenshots
WHEN old.filename IS NOT new.filename OR old.ocr_text IS NOT new.ocr_text BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id = new.id;
END;
CREATE TRIGGER shots_ad AFTER DELETE ON screenshots BEGIN
    DELETE FROM search WHERE rowid = old.id;
END;

CREATE TRIGGER st_ai AFTER INSERT ON screenshot_tags BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id = new.screenshot_id;
END;
CREATE TRIGGER st_ad AFTER DELETE ON screenshot_tags BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id = old.screenshot_id;
END;
CREATE TRIGGER sc_ai AFTER INSERT ON screenshot_collections BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id = new.screenshot_id;
END;
CREATE TRIGGER sc_ad AFTER DELETE ON screenshot_collections BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id = old.screenshot_id;
END;
CREATE TRIGGER tags_au AFTER UPDATE OF name ON tags WHEN old.name IS NOT new.name BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id IN (SELECT screenshot_id FROM screenshot_tags WHERE tag_id = new.id);
END;
CREATE TRIGGER collections_au AFTER UPDATE OF name ON collections WHEN old.name IS NOT new.name BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id IN (SELECT screenshot_id FROM screenshot_collections WHERE collection_id = new.id);
END;

INSERT INTO collections (name, created_at)
SELECT value, unixepoch() * 1000
FROM json_each('["Programming","University","Gaming","Work","Personal","Purchases"]');
