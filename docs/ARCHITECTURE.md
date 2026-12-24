# Architecture

```
crates/core    engine: storage, processing, search. No knowledge of Tauri or the interface.
src-tauri      desktop shell: window, tray, shortcut, capture, commands, image protocol.
src            React interface. Talks to the shell only through src/api.ts.
```

## Processing

```
scan ──bounded queue──> import (1 thread) ──> database: 'pending'
                                                   │
                       image workers (up to 4) <───┘  decode, thumbnail, hashes ──> 'ocr'
                         OCR workers (up to 3) <──────────────────────────────────────┘  ──> 'done'
                                                                                              │
                         look worker (1) <────────────────────────────────────────────────────┘
                           QR codes, then what the picture shows (column `looked`)
```

Progress is a column in the database, not state in memory. Each stage has a dispatcher that feeds a
small queue from `processing_status`, so an interrupted run resumes by itself and a large backlog
uses no memory. Folders still being imported are kept in `pending_imports` and scanned again after a
crash; files already imported are recognised by path and modification time.

Workers run below normal priority and block when idle. Results are announced to the interface at most
five times a second.

## Memory and startup

The web view is by far the most expensive part, so it exists only while a window does (`window.rs`). Started
with `--hidden`, as at sign-in, ScreenVault is one process with a tray icon, the shortcuts and the capture
tool, none of which need it. A closed window is kept for a minute, so that it reopens instantly, then
destroyed; with the last one the caches for searching go, too (`Vault::rest`). Windows with a running job or
an unsaved drawing stay.

| Measured on an i7-13650HX | 0.6 | 0.7 |
| --- | --- | --- |
| Started at sign-in: private memory | 79 to 82 MB in 7 processes | 3 MB in 1 process |
| The same: processor time | 1.3 to 1.6 s | 0.02 to 0.03 s |
| One minute after closing the window | as with the window open | 7 MB |
| Idle | - | 0 ms of processor time in 20 s |
| Opening the window from the tray | already loaded | 0.26 s to the first picture |

Unfinished processing waits for a minute after sign-in, unless the user opens or captures something
(`Pipeline::begin`). The text recogniser is let go after 20 idle seconds, the picture model after four minutes.

A window may not exist when something wants to tell it which screenshot to show. That is therefore kept in
`Windows::opening`, and the window asks for it when it is ready.

## File safety

- Copies are written to a temporary name and moved into place when complete; names are claimed
  atomically, so nothing is overwritten.
- Deleting goes through the Recycle Bin. The library entry is removed only after that succeeded.
- Moving the storage folder verifies each copy by checksum before the old file is removed.
- Restoring a backup merges. It never replaces or removes anything.
- Deleted images from watched folders are remembered in `forgotten_sources` so they do not return.

## Search

A query becomes a few bitmaps of ids (text match, collection, tag, recently added), which are
intersected. Then:

- up to 2,000 candidates: fetch and sort them;
- more: walk the index of the chosen order and keep ids in the bitmap until the page is full.

Both are fast where the other is slow. Paging uses the last sort key rather than an offset. "Best
match" ranks with BM25 up to 5,000 matches; beyond that newest-first is used, and the sort menu says
so. A new search interrupts the running one inside SQLite.

### What pictures show

`vision.rs` runs Google's SigLIP (base, 16 px patches, 224 px, 8-bit weights, Apache 2.0) with ONNX
Runtime on the processor. Pictures and phrases become 768 numbers each that point in similar directions
when they belong together. They are stored as bytes in `looks` and compared with all pictures at once:
10 ms for 100,000.

| Measured with `--example look` on 300 photos and 120 game screenshots | |
| --- | --- |
| Right photo among the first five for its caption | 96.7% |
| Right game among the first twelve for its name | 81.7% |
| Time per search | 19 ms |
| Time per picture, one core, in the background | about 0.2 s, 0.4 s for 1080p including QR codes |

The newer SigLIP 2 was tried in the same form; it is 170 MB larger and did worse (81% and 42%).

- The model is not in the installer. `Eyes::download` fetches it once when the user asks, from a pinned
  revision, checks every file against its SHA-256, and continues where an interrupted download stopped.
- The runtime library is loaded on first use, never at startup, so a problem with it cannot keep the app
  from opening. The model leaves the memory after four idle minutes.
- A picture counts as a match from an agreement of 0.055, if it also reaches 60% of the best one and
  stands out from the rest of the library. Made-up words therefore find nothing. The numbers come from the
  same test set: 99% of wrong pairs stay below 0.053, while right ones have 0.08 in the middle.
- Pictures more than 2.4 times as long as wide are cut into up to eight parts, and the best part counts.
- Text matches always come first. Then pictures, or close matches if those cover most of the query.

### Close matches

With fewer than 20 exact matches, images that match *most* of the query are added under their own
heading. This matters because recognition is never perfect: one unread word must not hide an image.

- Every distinct word in the library is kept in `words`. `fuzzy.rs` holds them in memory once needed and
  finds those one or two typing mistakes away, those containing the term, and joined or split words.
- Each term is worth more the rarer it is, so "sons of the forest" is about "sons" and "forest" in any
  language, without a list of filler words. An image must cover 40% of the query's worth.
- Quoted phrases are never guessed at.

The FTS5 table is contentless and kept in sync by triggers, all built on the `search_source` view.
`sv_index()` adds words that help finding things: parts of camelCase names, and likely OCR misreads
corrected (`Nu11Pointer` also as `NullPointer`). Because the view needs that function, the database
can be read but not written by other SQLite tools.

## Text recognition

Windows' built-in engine, behind the `OcrEngine` trait. Each image is read at its own size and
enlarged up to 2x, and the two results are merged by line position. Word recall on 40 renderings
(Consolas, Cascadia Mono, Segoe UI, Arial; 7 to 14 pt; dark and light):

| Preprocessing | Recall |
| --- | --- |
| none | 70.5% |
| 1.5x | 83.7% |
| 2x | 86.3% |
| 3x | 86.5% |
| **original + 2x merged (used)** | **86.9%** |

Merging also recovers whole lines that the enlarged pass sometimes drops.

Coloured titles need more: dark red on black is nearly invisible in brightness. If the image has enough
colour, two further passes read its *saturation*, at full and half size, and add lines found nowhere
else. On 60 poster-like images with ten colour pairs this raised titles found from 74% to 98%, without
adding stray words.

**Several languages.** With the language set to "every language" (empty), `ocr::open` reads with the user's own
recognition language first and then once with every other installed one (one plain pass each, without the colour
passes). `ocr::choose` keeps, per line, what reads best: a language with its own alphabet (Arabic, Cyrillic, Greek,
Chinese, Japanese, Korean) wins a line when at least 60% of what it read is that alphabet and it is not much shorter,
as English reads such lines as nonsense or as look-alike Latin letters; languages that share the Latin alphabet win
only with more real words ("été" over "6t6"). With one language installed nothing changes. Languages are added with
`Add-WindowsCapability Language.OCR~~~<tag>` in an elevated PowerShell that Windows asks permission for
(`src-tauri/src/languages.rs`); `ocr::languages_changed` makes engines open again.

**Accents.** The full-text index removes accents (`remove_diacritics 2`); fuzzy matching folds them too
(`fuzzy::fold`), so "telephone" is one typing mistake from "téléphone", not three.

When recognition improves, `ocr::VERSION` is raised and existing images are read again once, in the
background. Text edited by the user is kept (`text_edited`).

## Capture

`src-tauri/src/snip` is a native tool without a web view. One thread owns the overlay and card windows,
which exist, hidden, from startup. A capture copies the desktop into memory, paints the overlay off screen
and reveals it complete. Pointer moves repaint only what changed, directly, without timers.

| | Own tool | Windows snipping tool |
| --- | --- | --- |
| Shortcut to visible (1920 x 1080) | about 40 ms | about 510 ms |

A frame took 0.7 ms at the median and 3.6 ms at most over 2,400 pointer moves. Memory for the pictures
is held only while the overlay is open.

The windows on screen are listed, front to back with their titles, at the moment the desktop is copied. A
capture belongs to the window that was clicked, or else to the one visible in more than half of the area.
Its program is named after the description in the executable, as in Task Manager; for programs that host
others (Java, store apps) and engines that leave a placeholder there, the window title is used.
`program_tags` remembers the tag of each program by id, so renaming a tag is respected.

Handlers never run inside one another: state is in a `RefCell`, and messages Windows sends in the middle of
our own calls fall through to the default handling. `windows_tool.rs` drives the Windows tool for those who
prefer it, and is the fallback if ours cannot start.

### The Print Screen key

Windows opens its own tool with this key unless `PrintScreenKeyForSnippingEnabled` says otherwise.
`print_screen.rs` switches that off only while ScreenVault runs and the user wants it. The earlier value is
kept under `HKCU\Software\ScreenVault` and restored when the option is turned off, on exit, and by the
uninstaller (`installer.nsh`). Right after the setting changes, Windows accepts a registration of the key
but never delivers it, so it is repeated until the key is really held. `Win+Shift+S` belongs to Windows and cannot be registered by programs.

### Scrolling pages

`scroll.rs` turns the mouse wheel, waits until the area is still, and hands each picture to
`core/stitch.rs`. How far the page moved is decided by a vote: the picture is divided into narrow columns,
and every row of pixels that occurs exactly once in both pictures votes for the distance between its two
positions. Headers that stay in place, scroll bars and moving pictures are outvoted. Programs that draw text
anew at each position have no equal rows; for them the brightness profile of the rows is compared.

Each picture replaces everything from 35% of its height down. Fixed headers are above that line and buttons
floating at the bottom are overwritten by the next picture, so both appear only once. If a picture has
nothing in common with the last one, it goes back and takes a smaller step.

On a 3,600 px page in a classic window, no row differs from the original. A web page of 150 rows with a
sticky header and a floating button, in Edge with smooth scrolling, has every row once; 8,200 px take 10 s.

### Recording

`snip/screen.rs` reads the desktop from the graphics card (desktop duplication) and falls back to GDI across
monitors or if that is interrupted. `record.rs` adds the pointer and hands pictures to a thread that writes
MP4 through Media Foundation (`core/video.rs`, graphics card encoder if there is one) or GIF
(`core/animation.rs`, which stores only what changed and keeps exact colours up to 255). Pictures are sent
only when something has changed. Sound comes from WASAPI loopback; gaps are filled with silence so that it
stays in step.

A 1920 x 1080 recording used 31% of one core at 30 pictures a second and 51% at 60. The border and panel
are excluded from captures. An unfinished file is removed at the next start, as it cannot be played.

While something is recorded or scrolled, every capture shortcut ends it. It must never open the capture
screen: that covers everything with a still picture, so the computer seems frozen while the recording goes on
behind it, and its stop button is only an image. For the same reason capture shortcuts are ignored for 1.2 s
afterwards. `Busy`, `Saving` and the guard in `capture::session` are released however the work ends, so
neither the panel nor the lock can stay behind, and quitting waits for what is being saved.

GIFs are limited to 12 pictures a second and 960 px. Each picture has its own colours and stores only what changed;
small differences in colour are accepted where that makes the data shorter (lossy LZW, `animation::compress`). While
recording, speed comes first: up to 12 MB plus 2.5 MB a second, above which pictures are left out, never the last one.

If the result is larger than the `gif_size` setting, `animation::fit` makes it again. It tries its steps (size, pictures a
second, loss) on five short pieces from all over the recording and takes the first that should fit, then draws
parts of 12 pictures on several threads. A budget for each part keeps to the limit if the guess was wrong. The new
file replaces the old one only when it is complete, and quitting stops the work and keeps the recording as it was.
Measured with game footage at 960 x 540: 4 seconds went from 16.5 to 6.2 MB in 3 seconds, one minute from 142 to
5.8 MB (346 x 194) in 15 seconds, for a limit of 8 MB.

Videos get 0.05, 0.1 or 0.2 bits per pixel, by the `video_quality` setting: at most 3, 6 or 12 Mbit/s for 1080p at
30 pictures a second.

A window must never send itself messages without end: painting and clicks come last in its queue and would never
get their turn. The panel once asked to be told when the mouse leaves *while* being told so. It was dead from the
first time the mouse had left it, and one processor core was busy. `the_panel_still_answers_after_the_mouse_has_left_it`
guards against that.

Checked with real mouse and keyboard input, including a mouse that wanders over the panel and away again: five ways to stop each kind, repeated and random key presses,
stopping at once, quitting while recording, one minute under full load, and without desktop duplication.

### Drawing

The editor is a third window (`src/editor`). A fresh capture is held in memory, and nothing is written before
the user decides, so blurred content never reaches the library, the index or the text recognition. Drawings
are SVG over the untouched picture and are drawn into it once, when saving. A blur keeps only a few averaged
cells, each slightly off, and stores nothing else of the area. Quitting the app saves a fresh capture as it
is.

### Links and codes

`core/facts.rs` finds links, e-mail addresses, phone numbers and QR codes. What a picture says is not trusted:
the shell opens only `http(s)` addresses, plain e-mail addresses and phone numbers, and only on a click.

## Rules, favorites, saved searches

A rule is a search limited to names and recognised text. It runs inside the transaction that stores an
image's text, so a new image is never seen unfiled. Collection names are excluded on purpose: a rule for
"gaming" would otherwise match whatever is already in a collection called Gaming.

Saved searches reference their collection or tag by id, so renaming one does not break them, and keep
"last 30 days" relative. Backups contain all of this; restoring upgrades a temporary copy of the
backup's database first, so backups from older versions keep working.

## Interface

- `src/actions.ts` is the single list of actions. The keyboard, the command palette, the help and the
  shortcut settings are all generated from it. Only differences from the defaults are stored.
- Letters in shortcuts follow the printed key, digits the physical one, so AZERTY and others work.
- Quick Find is a second window with its own `Searcher`, so it cannot cancel a search in the main window.
- Each window loads only its own part of the interface.

## First use and feedback

`Tour.tsx` runs once (`tourDone`) and can be started again under Help. It is a modal dialog, so nothing behind it can be
pressed by accident; parts of the window are pointed at through a hole in its shade. Its third step takes a real screenshot.

`Thanks.tsx` asks for a star and feedback after three days and ten screenshots, at most twice, and never again after an
answer. It blocks nothing. Only fixed addresses of this project can be opened (`commands::open_project`); the problem form
gets the versions of ScreenVault and Windows through its address, where the user sees them before sending.

Settings are saved one after the other: two quick saves would otherwise start from the same state, and the second would
undo the first.

## Updates

`update.rs` uses the Tauri updater. When the main window opens, the interface asks for an update after 2.5 s; the engine
looks at most once a day (and once per start), only if `check_updates` is on. It fetches `latest.json` of the newest
GitHub release (the address is in `tauri.conf.json`), over HTTPS only. Nothing else is sent.

A new version is installed only if the user says so, and only if the installer's minisign signature matches the public
key built into ScreenVault. `requireSignedVersion` also makes the signature name the announced version, so an old,
genuinely signed installer cannot be passed off as a new one; and an older or equal version is never offered.

The offer is a "What's new" window (`Update.tsx`). `release.mjs` puts the CHANGELOG entries of the last few versions
into `latest.json`, each under a line `Version x.y.z`, and `whatsNew.ts` keeps those after the installed version, so a
skipped version is not missed. The notes come from the internet and are only shown as text, never as HTML. While the
update installs, the notes are kept in `localStorage`; the new version shows them once and removes them. Updating is refused while something is recorded or saved; a picture in the editor
is kept, as when quitting. The Print Screen key is given back just before the installer starts, and taken again by the
new version.

The private key never goes into the project or git. Releases are built with `TAURI_SIGNING_PRIVATE_KEY` pointing to it,
then `node scripts/release.mjs` writes the installer, `latest.json` and the release notes into
`Downloads/ScreenVault <version>`, and the winget manifests (`scripts/winget.mjs`) into its `winget` folder, ready for a
pull request to microsoft/winget-pkgs once the installer is published. All three go into the GitHub release. If the key is lost, installed copies can no
longer be updated by themselves: keep a copy of it offline.

## Security

What the interface can do is limited to ScreenVault's own commands (`capabilities/main.json`: no file system, shell or
HTTP access for the page). Its content security policy allows only local addresses, and name resolution is blocked for
the web view, so a page that went wrong still could not send anything.

- Files reach the interface only by library id (`media.rs`), never by path.
- Links, e-mail addresses and phone numbers found in pictures are checked again before they are opened: only `http`,
  `https`, `mailto:` and `tel:`. GitHub pages are fixed addresses.
- The picture search model comes from a fixed revision on huggingface.co and is checked against SHA-256 sums before use.
  Its runtime DLL is loaded by full path, with dependencies only from its own folder and System32.
- No keyboard hooks: shortcuts are registered with Windows, and the clipboard is read only on request.
- `npm audit` and `cargo audit`: no known vulnerabilities (20 December 2026). `cargo audit` names four crates as no
  longer maintained: `chrono`, and three that are only used on Linux.

## Private info and PDFs

"Hide private info" reads the picture in the editor with the same Windows recognizer as search, but keeps where each
word is (`ocr::OcrEngine::words`). `private.rs` joins the words of a line, looks for e-mail addresses, phone numbers,
card numbers (checked with the Luhn digit), IBANs (checked with their two check digits), IPv4 addresses, values after
"password:", "token=" and similar, and long letter-and-digit keys; each match becomes the area of the words it covers.
The editor turns them into ordinary blurs, one undo step. Dates, times, prices and version numbers are left alone
(tests in `private.rs`). The recognizer skips some lines, such as long runs of the same digit, so the user is told to
look over the result.

"Make it pretty" happens in the editor window (`src/editor/frame.ts`): the flattened picture is drawn on a gradient
canvas with padding, a rounded clip and a shadow. Space and corners grow with the shorter side of the picture.

`pdf.rs` writes PDF 1.4 by hand: an image object, a content stream and a page per picture, and the cross-reference
table. JPEG files are embedded as they are (DCTDecode), other pictures as zlib-compressed RGB on white (FlateDecode),
so nothing is lost. A4 and Letter pages turn for wide pictures, and pictures much taller than wide are cut into page
high slices. The file is written next to the target and renamed when complete.

## Pins, pasting and smaller copies

**Pins** are plain popup windows on the capture thread (`snip/pin.rs`), like the card: no web view, a picture of at
most 1600 px kept in a GDI bitmap, drawn scaled. They do not take the focus (`WS_EX_NOACTIVATE`, `MA_NOACTIVATE`), are
left out of captures (`WDA_EXCLUDEFROMCAPTURE`), and stack from the corner of their screen until moved. A click opens
the screenshot through the same callback as the card.

**The paste picker** (`paste.rs`) is a web view window like Quick Find. The shortcut remembers the window in front;
choosing a screenshot copies it, hides the picker, brings that window back and sends `Ctrl+V` with `SendInput`.
Windows does not let that reach programs running as administrator; the picture is on the clipboard anyway.

**Smaller copies** (`imaging::smaller`): at most 1600 px, encoded as JPEG (quality 82) and as PNG, and the lighter one
is kept in the cache folder and copied as a file. If the original is lighter, the original is copied.

## Languages

The interface is written in English; `src/i18n/fr.json` holds the French: exact texts, names of keys, nouns for
plurals, and patterns for texts with numbers or names in them (`$1` is a part as it was, `{1}` a part translated in
turn). In each window a `MutationObserver` translates text and the `title`, `aria-label` and `placeholder`
attributes as React writes them, so components need no changes and anything untranslated still shows, in English.
The user's own words are left alone: file names, OCR text, names of collections and tags (`translate="no"` and a
few classes). What Rust draws itself (capture screen, card, pins, tray menu, window titles) goes through
`screenvault_core::i18n::tr`, which reads the same file. Dates and numbers use the `fr-FR` locale. Picture search
puts French queries into English (`french.rs`, about 250 everyday words), as its model knows only English.

## Duplicates

Identical files share a SHA-256. Similar images are within a few bits of each other in a 64-bit DCT
hash, confirmed by a gradient hash and the aspect ratio. Instead of comparing all pairs, hashes are
bucketed by 16-bit quarters: two hashes at most 7 bits apart must have a quarter at most 1 bit apart.

## Benchmarks

`cargo run --release -p screenvault-core --bin bench -- <records>`, synthetic text of 60 to 180 words
per record, Intel i7-13650HX, 16 GB RAM. First page of 120 results, query planning never cached.

| | 1k | 10k | 100k | 500k |
| --- | --- | --- | --- | --- |
| All queries, median | 0.3 ms | 1.1 ms | 3.6 ms | 2.3 ms |
| All queries, 95th percentile | 1.8 ms | 2.0 ms | 9.7 ms | 40.7 ms |
| Very common word, 95th percentile | 1.9 ms | 2.3 ms | 12.5 ms | 59.0 ms |
| Open database and first page | 31 ms | 27 ms | 35 ms | 43 ms |
| Indexing, records per second | 3,760 | 3,481 | 2,321 | 1,679 |
| Database size | 3 MB | 28 MB | 262 MB | 1.3 GB |

Measured before close matches were added. With them, at 100k: 12.0 ms for the 95th percentile of all
queries, 3.7 ms for misspelt or incomplete ones, and about 1,550 records indexed per second.

## Known limits

- Protected video and HDR content may look wrong in captures, as with any tool that copies the desktop.
- The WebView2 runtime opens an HTTPS connection to a Microsoft address a few seconds after start. It
  comes from the runtime's own main process, and no command-line switch we tried prevents it. The page
  itself cannot reach the network: the content security policy allows only local addresses, and name
  resolution is blocked through `additionalBrowserArgs`. A firewall rule for `msedgewebview2.exe`
  would stop the runtime's connection, but affects every app that uses WebView2.
- Recognition covers the languages installed in Windows. Rows of a table may be read by column.
- Exact matches start at the beginning of a word. Middles and typos are found as close matches, for terms
  of four letters or more. Several words typed without any spaces are not taken apart.
- macOS and Linux: the engine is portable, but OCR, video and everything in `src-tauri/src/snip` need
  Windows.
- Picture search understands English best. It knows what is typically in a picture, not names of private
  people or places.
- Scrolling needs a page that reacts to the mouse wheel. Content that moves by itself over most of the area,
  or side areas that stay in place while the middle moves, may be joined badly; selecting only the moving
  part helps. The result is at most 30,000 px long.
- Recording games in exclusive full screen depends on the game. Protected video stays black.
- If the app is ended by force while recording, that recording is lost.
