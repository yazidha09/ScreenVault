-- 0: as recognised, 1: edited by the user, 2: unknown (read before this was recorded).
-- Lets a better recogniser re-read the library without touching the user's own corrections.
ALTER TABLE screenshots ADD COLUMN text_edited INTEGER NOT NULL DEFAULT 0;
UPDATE screenshots SET text_edited = 2 WHERE ocr_text IS NOT NULL;
