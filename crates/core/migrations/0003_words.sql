-- Every distinct word in the library, for finding near misses of a misspelt or misread word.
-- Words are only ever added: one that no longer occurs simply matches nothing.
CREATE TABLE words (
    id   INTEGER PRIMARY KEY,
    word TEXT NOT NULL UNIQUE
);

INSERT OR IGNORE INTO words (word)
SELECT j.value FROM screenshots s, json_each(sv_words(s.filename || ' ' || coalesce(s.ocr_text, ''))) j;
INSERT OR IGNORE INTO words (word) SELECT j.value FROM tags t, json_each(sv_words(t.name)) j;
INSERT OR IGNORE INTO words (word) SELECT j.value FROM collections c, json_each(sv_words(c.name)) j;

CREATE TRIGGER words_shots_ai AFTER INSERT ON screenshots BEGIN
    INSERT OR IGNORE INTO words (word)
    SELECT value FROM json_each(sv_words(new.filename || ' ' || coalesce(new.ocr_text, '')));
END;
CREATE TRIGGER words_shots_au AFTER UPDATE OF filename, ocr_text ON screenshots
WHEN old.filename IS NOT new.filename OR old.ocr_text IS NOT new.ocr_text BEGIN
    INSERT OR IGNORE INTO words (word)
    SELECT value FROM json_each(sv_words(new.filename || ' ' || coalesce(new.ocr_text, '')));
END;
CREATE TRIGGER words_tags_ai AFTER INSERT ON tags BEGIN
    INSERT OR IGNORE INTO words (word) SELECT value FROM json_each(sv_words(new.name));
END;
CREATE TRIGGER words_tags_au AFTER UPDATE OF name ON tags BEGIN
    INSERT OR IGNORE INTO words (word) SELECT value FROM json_each(sv_words(new.name));
END;
CREATE TRIGGER words_collections_ai AFTER INSERT ON collections BEGIN
    INSERT OR IGNORE INTO words (word) SELECT value FROM json_each(sv_words(new.name));
END;
CREATE TRIGGER words_collections_au AFTER UPDATE OF name ON collections BEGIN
    INSERT OR IGNORE INTO words (word) SELECT value FROM json_each(sv_words(new.name));
END;
