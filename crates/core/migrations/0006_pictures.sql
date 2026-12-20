-- Length of a recording in ms; NULL for still images.
ALTER TABLE screenshots ADD COLUMN duration INTEGER;
-- What the QR codes in the picture say, one per line. Searched together with its text.
ALTER TABLE screenshots ADD COLUMN codes TEXT;
-- How far the picture itself has been studied. 0: not at all, 1: QR codes read, 3: its content is
-- also described in `looks`, 4: unreadable.
ALTER TABLE screenshots ADD COLUMN looked INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_shots_looked ON screenshots (looked, id, processing_status) WHERE looked < 3;

-- What a picture shows, as numbers that can be compared with a description in words (see vision.rs).
-- Long pictures have several rows, one per part.
CREATE TABLE looks (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    screenshot_id INTEGER NOT NULL REFERENCES screenshots (id) ON DELETE CASCADE,
    vector        BLOB NOT NULL
);
CREATE INDEX idx_looks_shot ON looks (screenshot_id);

DROP VIEW search_source;
CREATE VIEW search_source AS
SELECT s.id,
       sv_index(s.filename || coalesce(' ' || s.window_title, '')) AS filename,
       sv_index(coalesce(s.ocr_text, '') || coalesce(char(10) || s.codes, '')) AS ocr_text,
       (SELECT group_concat(t.name, ' ') FROM screenshot_tags st JOIN tags t ON t.id = st.tag_id
         WHERE st.screenshot_id = s.id) AS tags,
       (SELECT group_concat(c.name, ' ') FROM screenshot_collections sc JOIN collections c ON c.id = sc.collection_id
         WHERE sc.screenshot_id = s.id) AS collections
FROM screenshots s;

CREATE TRIGGER shots_codes_au AFTER UPDATE OF codes ON screenshots WHEN old.codes IS NOT new.codes BEGIN
    INSERT OR REPLACE INTO search (rowid, filename, ocr_text, tags, collections)
    SELECT * FROM search_source WHERE id = new.id;
    INSERT OR IGNORE INTO words (word) SELECT value FROM json_each(sv_words(coalesce(new.codes, '')));
END;
