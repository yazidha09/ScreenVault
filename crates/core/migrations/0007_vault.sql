-- The vault (see vault.rs): what each locked screenshot is, encrypted. Its picture and thumbnail are
-- encrypted files named after its id. Nothing here can be read without the password.
CREATE TABLE vault (
    id       TEXT    PRIMARY KEY,   -- random, also names its files
    added_at INTEGER NOT NULL,      -- unix ms
    info     BLOB    NOT NULL       -- encrypted JSON
) WITHOUT ROWID;
