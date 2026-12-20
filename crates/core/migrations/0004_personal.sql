ALTER TABLE screenshots ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_shots_favorite ON screenshots (id) WHERE favorite = 1;

ALTER TABLE collections ADD COLUMN color TEXT;

-- The collection or tag is a real reference so that renaming it keeps the search working.
-- `query` is JSON owned by the interface: text, order and filters.
CREATE TABLE saved_searches (
    id            INTEGER PRIMARY KEY,
    name          TEXT NOT NULL UNIQUE COLLATE NOCASE,
    query         TEXT NOT NULL,
    collection_id INTEGER REFERENCES collections (id) ON DELETE CASCADE,
    tag_id        INTEGER REFERENCES tags (id) ON DELETE CASCADE
);

-- "Images whose text or name matches `words` belong in this collection / get this tag."
CREATE TABLE rules (
    id            INTEGER PRIMARY KEY,
    words         TEXT NOT NULL,
    collection_id INTEGER REFERENCES collections (id) ON DELETE CASCADE,
    tag_id        INTEGER REFERENCES tags (id) ON DELETE CASCADE,
    CHECK ((collection_id IS NULL) <> (tag_id IS NULL))
);
