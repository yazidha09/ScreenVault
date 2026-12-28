-- The web address of the page a browser showed when the screenshot was taken (see app's address.rs).
ALTER TABLE screenshots ADD COLUMN page_url TEXT;
