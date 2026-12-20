-- Title of the window a screenshot was taken of.
ALTER TABLE screenshots ADD COLUMN window_title TEXT;

-- Which tag stands for which program. By id, so that renaming the tag "Brave Browser" to "Brave" is
-- respected by the next capture.
CREATE TABLE program_tags (
    program TEXT PRIMARY KEY,
    tag_id  INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE
) WITHOUT ROWID;

-- The title is searched together with the file name: both say what the picture is.
DROP VIEW search_source;
CREATE VIEW search_source AS
SELECT s.id,
       sv_index(s.filename || coalesce(' ' || s.window_title, '')) AS filename,
       sv_index(s.ocr_text) AS ocr_text,
       (SELECT group_concat(t.name, ' ') FROM screenshot_tags st JOIN tags t ON t.id = st.tag_id
         WHERE st.screenshot_id = s.id) AS tags,
       (SELECT group_concat(c.name, ' ') FROM screenshot_collections sc JOIN collections c ON c.id = sc.collection_id
         WHERE sc.screenshot_id = s.id) AS collections
FROM screenshots s;

CREATE TRIGGER words_titles_ai AFTER INSERT ON screenshots WHEN new.window_title IS NOT NULL BEGIN
    INSERT OR IGNORE INTO words (word) SELECT value FROM json_each(sv_words(new.window_title));
END;
