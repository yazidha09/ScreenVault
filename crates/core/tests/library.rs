//! End-to-end tests through the real pipeline: files on disk, worker threads, SQLite.

use screenvault_core::db::Db;
use screenvault_core::organize::{self, Kind};
use screenvault_core::pipeline::{CaptureTag, CapturedFrom, Event, ImportSummary, Origin, Pipeline};
use screenvault_core::search::{Cursor, Query, Searcher, Sort};
use screenvault_core::settings::{ImportMode, Settings};
use screenvault_core::saved::SavedSearch;
use screenvault_core::{backup, duplicates, library, moved, rules, saved, Error};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct App {
    dir: tempfile::TempDir,
    db: Arc<Db>,
    pipeline: Pipeline,
    imports: Receiver<ImportSummary>,
    search: Searcher,
}

fn settings(dir: &Path) -> Settings {
    Settings { storage_dir: dir.join("store"), cache_dir: dir.join("cache"), ocr_enabled: false, ..Default::default() }
}

impl App {
    fn new(edit: impl FnOnce(&mut Settings)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut s = settings(dir.path());
        edit(&mut s);
        let db = Arc::new(Db::open(&dir.path().join("library.db")).unwrap());
        let (tx, imports) = channel();
        let tx = Mutex::new(tx);
        let sink = Box::new(move |e| {
            if let Event::ImportFinished(s) = e {
                let _ = tx.lock().unwrap().send(s);
            }
        });
        let pipeline = Pipeline::start(db.clone(), s, sink).unwrap();
        Self { dir, db, pipeline, imports, search: Searcher::default() }
    }
    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    /// Writes a distinct image and returns its path.
    fn image(&self, rel: &str, seed: u8) -> PathBuf {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        pattern(seed).save(&p).unwrap();
        p
    }
    fn import(&self, p: PathBuf) -> ImportSummary {
        self.import_as(p, Origin::User)
    }
    fn import_as(&self, p: PathBuf, origin: Origin) -> ImportSummary {
        self.pipeline.import(vec![p], origin).unwrap();
        let s = self.imports.recv_timeout(Duration::from_secs(30)).unwrap();
        self.settle();
        s
    }
    fn settle(&self) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let p = self.pipeline.progress().unwrap();
            if p.pending_images + p.pending_ocr + p.pending_looks == 0 {
                return;
            }
            assert!(Instant::now() < end, "processing did not finish: {p:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn names(&self, q: Query) -> Vec<String> {
        let page = self.search.page(&self.db, &q, None, 100).unwrap();
        assert_eq!(self.search.count(&self.db, &q).unwrap() as usize, page.items.len());
        page.items.into_iter().map(|i| i.filename).collect()
    }
    fn find(&self, text: &str) -> Vec<String> {
        self.names(Query { text: text.into(), sort: Sort::Name, ..Default::default() })
    }
    fn id(&self, name: &str) -> i64 {
        let q = Query { sort: Sort::Name, ..Default::default() };
        let page = self.search.page(&self.db, &q, None, 500).unwrap();
        page.items.iter().find(|i| i.filename == name).unwrap_or_else(|| panic!("no {name}")).id
    }
}

fn pattern(seed: u8) -> image::RgbImage {
    image::RgbImage::from_fn(320, 200, |x, y| {
        let v = (x / 20 * (seed as u32 * 2 + 3) + y / 20 * (seed as u32 + 7)) % 11;
        image::Rgb([(v * 23) as u8, seed.wrapping_mul(40), 255 - (v * 20) as u8])
    })
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

const POSTER: &str = "dragon quest";

fn files_under(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| {
        d.flatten().map(|e| if e.path().is_dir() { files_under(&e.path()) } else { 1 }).sum()
    })
}

#[test]
fn import_copies_processes_and_skips_known_files() {
    let app = App::new(|_| {});
    app.image("in/Screenshot 2026-03-14 091500.png", 1);
    app.image("in/sub/b.jpg", 2);
    std::fs::write(app.path("in/fake.png"), b"not an image").unwrap();
    std::fs::write(app.path("in/notes.txt"), b"ignored").unwrap();

    let s = app.import(app.path("in"));
    assert_eq!((s.imported, s.skipped, s.failed), (2, 0, 1));
    assert_eq!(s.failures[0].0, "fake.png");

    let d = library::detail(&app.db, app.id("Screenshot 2026-03-14 091500.png")).unwrap();
    assert!(d.managed && d.file_exists);
    assert_eq!((d.item.width, d.item.height, d.item.status.as_str()), (320, 200, "done"));
    assert!(d.file_path.contains("2026\\03") || d.file_path.contains("2026/03"));
    assert!(library::thumbnail(&app.db, &app.path("cache"), d.item.id).unwrap().exists());
    assert!(app.path("in/sub/b.jpg").exists(), "originals stay");

    let again = app.import(app.path("in"));
    assert_eq!((again.imported, again.skipped), (0, 2));
    assert_eq!(files_under(&app.path("store")), 2, "no stray copies or partial files");
}

#[test]
fn reference_mode_leaves_files_in_place() {
    let app = App::new(|s| s.import_mode = ImportMode::Reference);
    let p = app.image("in/a.png", 1);
    app.import(p.clone());
    let id = app.id("a.png");
    assert_eq!(Path::new(&library::detail(&app.db, id).unwrap().file_path), p);
    assert_eq!(library::rename(&app.db, id, "better name").unwrap(), "better name.png");
    assert!(p.exists(), "a referenced file is never renamed");
    assert_eq!(files_under(&app.path("store")), 0);
    library::delete(&app.db, &app.path("cache"), &[id], false).unwrap();
    assert!(p.exists());
}

#[test]
fn deleted_images_do_not_return_from_watched_folders() {
    let app = App::new(|_| {});
    let p = app.image("in/a.png", 1);
    assert_eq!(app.import_as(p.clone(), Origin::Watch).imported, 1);
    library::delete(&app.db, &app.path("cache"), &[app.id("a.png")], false).unwrap();
    assert_eq!(app.import_as(p.clone(), Origin::Watch).imported, 0);
    assert_eq!(app.import(p).imported, 1, "importing by hand brings it back");
}

#[test]
fn rename_is_safe_on_disk() {
    let app = App::new(|_| {});
    app.image("in/2026-03-14 091500 a.png", 1);
    app.image("in/2026-03-14 091500 b.png", 2);
    app.import(app.path("in"));
    let id = app.id("2026-03-14 091500 a.png");
    let taken = library::rename(&app.db, id, "2026-03-14 091500 b").unwrap();
    assert_eq!(taken, "2026-03-14 091500 b (2).png");
    assert_eq!(library::rename(&app.db, id, "2026-03-14 091500 B (2)").unwrap(), "2026-03-14 091500 B (2).png");
    assert!(library::detail(&app.db, id).unwrap().file_exists);
    assert_eq!(files_under(&app.path("store")), 2);
}

#[test]
fn search_covers_names_text_tags_and_collections() {
    let app = App::new(|_| {});
    for (i, n) in ["alpha", "beta", "gamma"].iter().enumerate() {
        app.image(&format!("in/{n}.png"), i as u8 + 1);
    }
    app.import(app.path("in"));
    let (a, b, g) = (app.id("alpha.png"), app.id("beta.png"), app.id("gamma.png"));
    library::set_text(&app.db, a, "java.lang.NullPointerException at Main").unwrap();
    library::set_text(&app.db, b, "Café receipt").unwrap();
    let tag = organize::create(&app.db, Kind::Tag, "urgent stuff").unwrap();
    organize::assign(&app.db, Kind::Tag, tag, &[b, g], true).unwrap();
    let col = organize::list(&app.db, Kind::Collection).unwrap().into_iter().find(|c| c.name == "University").unwrap().id;
    organize::assign(&app.db, Kind::Collection, col, &[g], true).unwrap();

    assert_eq!(app.find("alph"), ["alpha.png"]);
    assert_eq!(app.find("nullpointer"), ["alpha.png"]);
    assert_eq!(app.find("exception"), ["alpha.png"], "camelCase parts");
    assert_eq!(app.find("cafe"), ["beta.png"], "accents");
    assert_eq!(app.find("urgent"), ["beta.png", "gamma.png"]);
    assert_eq!(app.find("urgent university"), ["gamma.png"], "terms may match different fields");
    assert_eq!(app.find("\"lang nullpointerexception\""), ["alpha.png"]);
    assert_eq!(app.find("main lang zebra"), ["alpha.png"], "close: all but one word");
    assert!(app.find("*\"(").is_empty());
    assert_eq!(app.names(Query { tag_id: Some(tag), collection_id: Some(col), ..Default::default() }), ["gamma.png"]);
    assert_eq!(app.names(Query { formats: vec!["jpg".into()], ..Default::default() }).len(), 0);

    // The index follows every kind of change.
    organize::rename(&app.db, Kind::Collection, col, "Campus").unwrap();
    assert!(app.find("university").is_empty());
    assert_eq!(app.find("campus"), ["gamma.png"]);
    organize::assign(&app.db, Kind::Tag, tag, &[b], false).unwrap();
    assert_eq!(app.find("urgent"), ["gamma.png"]);
    organize::delete(&app.db, Kind::Tag, tag).unwrap();
    assert!(app.find("urgent").is_empty());
    library::delete(&app.db, &app.path("cache"), &[a], false).unwrap();
    assert!(app.find("nullpointer").is_empty());
    assert!(organize::create(&app.db, Kind::Collection, " campus ").is_err(), "names are unique");
}

#[test]
fn rules_file_images_by_themselves() {
    let app = App::new(|_| {});
    let label = |kind, name: &str| organize::list(&app.db, kind).unwrap().into_iter().find(|l| l.name == name).unwrap();
    app.image("in/invoice march.png", 1);
    app.image("in/holiday.png", 2);
    app.import(app.path("in"));
    let tag = organize::create(&app.db, Kind::Tag, "money").unwrap();
    let purchases = label(Kind::Collection, "Purchases").id;
    assert_eq!(rules::count(&app.db, "receipt, invoice march").unwrap(), 1);
    assert_eq!(rules::create(&app.db, " receipt ,, invoice ", Kind::Collection, purchases, true).unwrap(), 1);
    assert_eq!(rules::create(&app.db, "invoice", Kind::Tag, tag, false).unwrap(), 0);
    assert!(rules::create(&app.db, " ,*, ", Kind::Tag, tag, false).is_err());
    assert_eq!(rules::list(&app.db).unwrap()[0].words, "receipt, invoice");
    assert_eq!(label(Kind::Collection, "Purchases").count, 1);
    assert_eq!(label(Kind::Tag, "money").count, 0);

    // New images, matched by either alternative. A collection's own name must not trigger a rule.
    app.image("more/RECEIPT april.png", 3);
    app.image("more/invoice may.png", 4);
    app.import(app.path("more"));
    assert_eq!(label(Kind::Collection, "Purchases").count, 3);
    assert_eq!(label(Kind::Tag, "money").count, 1);
    assert_eq!(rules::count(&app.db, "purchases").unwrap(), 0);
    organize::delete(&app.db, Kind::Tag, tag).unwrap();
    assert_eq!(rules::list(&app.db).unwrap().len(), 1, "a rule goes with its tag");
}

#[test]
fn captures_are_tagged_with_their_window() {
    let app = App::new(|_| {});
    let shoot = |seed, title: &str, tag| {
        let rgba = image::DynamicImage::ImageRgb8(pattern(seed)).into_rgba8().into_raw();
        let from = CapturedFrom { title: title.into(), tag, page: None };
        let id = app.pipeline.add_image(rgba, 320, 200, "Capture", Some(&from)).unwrap();
        app.settle();
        library::detail(&app.db, id).unwrap()
    };
    let brave = || Some(CaptureTag::Program("Brave Browser".into()));
    let tags = || organize::list(&app.db, Kind::Tag).unwrap();

    let first = shoot(1, "Funny cats - YouTube - Brave", brave());
    assert_eq!(first.window_title.as_deref(), Some("Funny cats - YouTube - Brave"));
    let tag = tags().remove(0);
    assert_eq!((tag.name.as_str(), tag.count, first.tag_ids), ("Brave Browser", 1, vec![tag.id]));
    assert_eq!(app.find("funny cats").len(), 1, "the title is searchable");
    assert_eq!(app.find("funy cats").len(), 1, "and forgives typos");

    // A renamed tag keeps standing for its program.
    organize::rename(&app.db, Kind::Tag, tag.id, "Brave").unwrap();
    shoot(2, "News - Brave", brave());
    assert_eq!(tags().iter().map(|t| (t.name.as_str(), t.count)).collect::<Vec<_>>(), [("Brave", 2)]);

    // An existing tag is reused whatever its case, and long titles are shortened, not refused.
    shoot(3, "x", Some(CaptureTag::Name("BRAVE".into())));
    assert_eq!(tags()[0].count, 3);
    shoot(4, "y", Some(CaptureTag::Name("é".repeat(90))));
    assert!(tags().iter().any(|t| t.name.chars().count() == 60));
    let plain = shoot(5, "", Some(CaptureTag::Program("  ".into())));
    assert_eq!((plain.window_title, plain.tag_ids.len()), (None, 0));

    // Rules see titles as well.
    let col = organize::create(&app.db, Kind::Collection, "Videos").unwrap();
    assert_eq!(rules::create(&app.db, "youtube", Kind::Collection, col, true).unwrap(), 1);
}

#[test]
fn favorites_filter_and_combine_with_search() {
    let app = App::new(|_| {});
    for (i, n) in ["red car", "red bus", "blue car"].iter().enumerate() {
        app.image(&format!("in/{n}.png"), i as u8 + 1);
    }
    app.import(app.path("in"));
    library::set_favorite(&app.db, &[app.id("red car.png"), app.id("blue car.png")], true).unwrap();
    let q = |text: &str| Query { text: text.into(), favorites: true, sort: Sort::Name, ..Default::default() };
    assert_eq!(app.names(q("")), ["blue car.png", "red car.png"]);
    assert_eq!(app.names(q("red")), ["red car.png"]);
    library::set_favorite(&app.db, &[app.id("red car.png")], false).unwrap();
    assert_eq!(app.names(q("")), ["blue car.png"]);
}

#[test]
fn close_matches_forgive_typos_missing_words_and_fragments() {
    let app = App::new(|_| {});
    for (i, name) in ["game", "notes", "recipe", "chat", "code"].iter().enumerate() {
        app.image(&format!("in/{name}.png"), i as u8 + 1);
    }
    app.import(app.path("in"));
    let set = |name: &str, text: &str| library::set_text(&app.db, app.id(name), text).unwrap();
    // As really read from a game's title: "of the" is missing and stray characters crept in.
    set("game.png", "SONS%E\nFOREST\n-73%\n$4.04 USD");
    set("notes.png", "the history of the university and of the town, notes of the lecture");
    set("recipe.png", "the best of the soups, slice of the bread");
    set("chat.png", "screen shot of the settings of the app");
    set("code.png", "java.lang.NullPointerException at configuration");
    let find = |text: &str, sort| {
        let q = Query { text: text.into(), sort, ..Default::default() };
        let p = app.search.page(&app.db, &q, None, 50).unwrap();
        assert_eq!(app.search.count(&app.db, &q).unwrap() as usize, p.items.len());
        assert_eq!(app.search.ids(&app.db, &q).unwrap().len(), p.items.len());
        (p.items.into_iter().map(|i| i.filename).collect::<Vec<_>>(), p.sections.first().map(|s| s.from))
    };
    for text in [
        "sons of the forest",
        "sons of the foreset",
        "SONS OF THE FORREST",
        "son of the forest",
        "the forest",
        "froest",
        "orest",
        "for est",
        "forest zombies",
    ] {
        assert_eq!(find(text, Sort::Relevance), (vec!["game.png".to_owned()], Some(0)), "{text}");
        assert_eq!(find(text, Sort::Newest), (vec!["game.png".to_owned()], Some(0)), "{text}, by date");
    }
    assert_eq!(find("forest", Sort::Relevance), (vec!["game.png".to_owned()], None), "exact stays exact");
    assert_eq!(find("screenshot", Sort::Relevance).0, ["chat.png"], "word split by the reader");
    assert_eq!(find("null pointer exeption", Sort::Relevance).0, ["code.png"]);
    assert_eq!(find("confguration", Sort::Relevance).0, ["code.png"]);
    // Exact first, then close ones.
    set("notes.png", "sons of the forest, a review");
    assert_eq!(
        find("sons of the forest", Sort::Relevance),
        (vec!["notes.png".to_owned(), "game.png".to_owned()], Some(1))
    );
    // Nonsense and quoted phrases are not guessed at.
    assert!(find("xqzvbn", Sort::Relevance).0.is_empty());
    assert!(find("the xqzvbn", Sort::Relevance).0.is_empty());
    assert!(find("\"foreset\"", Sort::Relevance).0.is_empty());
    // Other filters still apply.
    let q = Query { text: "foreset".into(), formats: vec!["jpg".into()], ..Default::default() };
    assert!(app.search.page(&app.db, &q, None, 50).unwrap().items.is_empty());

    // With enough images for filler words to be common, as in any real library: a word typed
    // correctly beats one that merely contains it, even when that one has all the filler words too.
    fill(&app.db, 60);
    app.db
        .write(|tx| Ok(tx.execute("UPDATE screenshots SET ocr_text = 'end of the day' WHERE file_path LIKE 'x:/%'", [])?))
        .unwrap();
    set("notes.png", "the reasons of the town");
    let (names, _) = find("sons of the", Sort::Relevance);
    assert_eq!(names, ["game.png", "notes.png"], "and images with nothing but filler words stay out");
}

/// Inserts rows directly, for tests that need many.
fn fill(db: &Db, n: i64) {
    db.write(|tx| {
        tx.execute(
            "WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < ?1)
             INSERT INTO screenshots (file_path, filename, captured_at, imported_at, file_size, file_format,
                                      sha256, managed, processing_status, ocr_text)
             SELECT 'x:/' || i, 'shot ' || (i % 50) || '.png', 1700000000000 + (i * 7919 % 1000) * 60000, i,
                    i % 97, CASE i % 3 WHEN 0 THEN 'png' ELSE 'jpg' END, zeroblob(32), 0, 'done',
                    'common ' || CASE WHEN i % 10 = 0 THEN 'tenth' ELSE '' END FROM k",
            [n],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn paging_returns_everything_once_in_order() {
    let app = App::new(|_| {});
    fill(&app.db, 7_000);
    let base = Query { formats: vec!["jpg".into()], from: Some(1_700_000_600_000), ..Default::default() };
    // "common" exceeds both thresholds (index walk, no ranking); "tenth" stays below them.
    for (text, sort) in [
        ("", Sort::Newest),
        ("", Sort::Oldest),
        ("", Sort::Name),
        ("", Sort::Size),
        ("common", Sort::Relevance),
        ("common", Sort::Name),
        ("tenth", Sort::Relevance),
        ("tenth", Sort::Size),
    ] {
        let q = Query { text: text.into(), sort, ..base.clone() };
        let mut all = Vec::new();
        let mut cursor: Option<Cursor> = None;
        loop {
            let p = app.search.page(&app.db, &q, cursor.as_ref(), 333).unwrap();
            all.extend(p.items);
            cursor = p.next;
            if cursor.is_none() {
                break;
            }
        }
        let want = (1..=7_000i64)
            .filter(|i| i % 3 != 0 && (i * 7919 % 1000) >= 10 && (text != "tenth" || i % 10 == 0))
            .count();
        assert_eq!(all.len(), want, "{text:?} {sort:?}");
        assert_eq!(app.search.count(&app.db, &q).unwrap() as usize, want);
        assert_eq!(app.search.ids(&app.db, &q).unwrap().len(), want);
        let unique: std::collections::HashSet<i64> = all.iter().map(|i| i.id).collect();
        assert_eq!(unique.len(), want);
        assert!(all.windows(2).all(|w| match sort {
            Sort::Newest => w[0].captured_at >= w[1].captured_at,
            Sort::Oldest => w[0].captured_at <= w[1].captured_at,
            Sort::Name => w[0].filename.to_lowercase() <= w[1].filename.to_lowercase(),
            Sort::Size => w[0].file_size >= w[1].file_size,
            Sort::Relevance => true,
        }));
    }
    let months = library::timeline(&app.db).unwrap();
    assert_eq!(months.iter().map(|m| m.count).sum::<i64>(), 7_000);
}

#[test]
fn a_newer_search_cancels_the_running_one() {
    let app = App::new(|_| {});
    fill(&app.db, 60_000);
    let slow = Query { text: "common".into(), ..Default::default() };
    let cancelled = std::thread::scope(|s| {
        let h = s.spawn(|| (0..200).filter(|_| {
            matches!(app.search.page(&app.db, &slow, None, 50), Err(Error::Cancelled))
        }).count());
        while !h.is_finished() {
            // Distinct text each time, otherwise the plan cache answers instantly.
            let _ = app.search.page(&app.db, &Query { text: "tenth".into(), ..Default::default() }, None, 1);
        }
        h.join().unwrap()
    });
    assert!(cancelled > 0);
    assert_eq!(app.search.page(&app.db, &slow, None, 50).unwrap().items.len(), 50, "still works afterwards");
}

#[test]
fn interrupted_work_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let img = dir.path().join("left-over.png");
    let queued = dir.path().join("queued/x.png");
    std::fs::create_dir_all(queued.parent().unwrap()).unwrap();
    pattern(3).save(&img).unwrap();
    pattern(4).save(&queued).unwrap();
    // State as left by a crash: one image registered but unprocessed, one folder not yet imported.
    let db = Arc::new(Db::open(&dir.path().join("library.db")).unwrap());
    db.write(|tx| {
        tx.execute(
            "INSERT INTO screenshots (file_path, filename, captured_at, imported_at, file_size, file_format, sha256, managed)
             VALUES (?1, 'left-over.png', 1, 1, 1, 'png', zeroblob(32), 0)",
            [img.to_string_lossy()],
        )?;
        tx.execute("INSERT INTO pending_imports VALUES (?1)", [queued.parent().unwrap().to_string_lossy()])?;
        Ok(())
    })
    .unwrap();
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let p = Pipeline::start(db.clone(), settings(dir.path()), Box::new(move |e| {
        if let Event::ImportFinished(s) = e {
            let _ = tx.lock().unwrap().send(s);
        }
    }))
    .unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(20)).unwrap().imported, 1);
    let end = Instant::now() + Duration::from_secs(20);
    while p.progress().unwrap().pending_images > 0 {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(library::detail(&db, 1).unwrap().item.width, 320);
    let left: i64 = db.read(|c| Ok(c.query_row("SELECT count(*) FROM pending_imports", [], |r| r.get(0))?)).unwrap();
    assert_eq!(left, 0);
}

#[test]
fn damaged_images_fail_visibly_and_can_be_retried() {
    let app = App::new(|_| {});
    let good = std::fs::read(app.image("tmp/ok.png", 1)).unwrap();
    let p = app.path("in/cut.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, &good[..good.len() / 3]).unwrap();
    app.import(p);
    let id = app.id("cut.png");
    let d = library::detail(&app.db, id).unwrap();
    assert_eq!(d.item.status, "failed");
    assert!(d.error.is_some());
    std::fs::write(&d.file_path, &good).unwrap();
    library::retry(&app.db, None).unwrap();
    app.pipeline.wake();
    app.settle();
    assert_eq!(library::detail(&app.db, id).unwrap().item.status, "done");
}

#[test]
fn duplicates_are_grouped() {
    let app = App::new(|_| {});
    let a = app.image("in/a.png", 1);
    std::fs::copy(&a, app.path("in/a-copy.png")).unwrap();
    image::open(&a).unwrap().resize_exact(300, 188, image::imageops::FilterType::Triangle).save(app.path("in/a-small.png")).unwrap();
    app.image("in/other.png", 5);
    app.import(app.path("in"));
    let exact = duplicates::exact(&app.db).unwrap();
    assert_eq!(exact.groups.len(), 1);
    assert_eq!(exact.groups[0].items.len(), 2);
    assert!(exact.reclaimable_bytes > 0);
    let similar = duplicates::similar(&app.db, 5).unwrap();
    assert_eq!(similar.groups.len(), 1);
    assert_eq!(similar.groups[0].items.len(), 3);
}

#[test]
fn skip_duplicates_setting_leaves_no_files_behind() {
    let app = App::new(|s| s.skip_exact_duplicates = true);
    let a = app.image("in/a.png", 1);
    std::fs::copy(&a, app.path("in/b.png")).unwrap();
    let s = app.import(app.path("in"));
    assert_eq!((s.imported, s.skipped), (1, 1));
    assert_eq!(files_under(&app.path("store")), 1);
}

#[test]
fn captures_are_stored_and_not_imported_twice() {
    let app = App::new(|_| {});
    let rgba = image::DynamicImage::ImageRgb8(pattern(6)).into_rgba8();
    app.pipeline.add_image(rgba.clone().into_raw(), 320, 200, "Capture", None).unwrap();
    app.settle();
    let names = app.names(Query::default());
    assert!(names[0].starts_with("Capture "));
    // Windows' own automatically saved copy of the same capture arrives through a watched folder.
    let p = app.path("in/Screenshot.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    rgba.save(&p).unwrap();
    assert_eq!(app.import_as(p, Origin::Watch).imported, 0);
}

#[test]
fn backup_restores_into_an_empty_library_and_merges_into_a_full_one() {
    let app = App::new(|_| {});
    app.image("in/a.png", 1);
    app.image("in/b.png", 2);
    app.import(app.path("in"));
    let a = app.id("a.png");
    library::set_text(&app.db, a, "precious words").unwrap();
    let tag = organize::create(&app.db, Kind::Tag, "kept").unwrap();
    organize::assign(&app.db, Kind::Tag, tag, &[a], true).unwrap();
    library::set_favorite(&app.db, &[a], true).unwrap();
    let work = organize::list(&app.db, Kind::Collection).unwrap().into_iter().find(|c| c.name == "Work").unwrap().id;
    organize::set_color(&app.db, work, Some("#ff8800")).unwrap();
    assert!(organize::set_color(&app.db, work, Some("red;}")).is_err());
    rules::create(&app.db, "invoice", Kind::Tag, tag, false).unwrap();
    let search = SavedSearch { id: 0, name: "Mine".into(), query: "{}".into(), collection_id: None, tag_id: Some(tag) };
    saved::create(&app.db, &search).unwrap();
    assert!(saved::create(&app.db, &search).is_err(), "names are unique");
    let report = backup::create(&app.db, app.dir.path(), &|_, _| {}).unwrap();
    assert_eq!((report.done, report.failed.len()), (2, 0));

    let other = App::new(|_| {});
    let store = other.path("store");
    let r = backup::restore(&other.db, &store, &report.folder, &|_, _| {}).unwrap();
    assert_eq!((r.done, r.skipped, r.failed.len()), (2, 0, 0), "{:?}", r.failed);
    assert_eq!(other.find("precious"), ["a.png"]);
    assert_eq!(other.find("kept"), ["a.png"]);
    assert_eq!(files_under(&store), 2);
    let r = backup::restore(&other.db, &store, &report.folder, &|_, _| {}).unwrap();
    assert_eq!((r.done, r.skipped), (0, 2));
    assert_eq!(files_under(&store), 2);
    assert_eq!(other.names(Query { favorites: true, ..Default::default() }), ["a.png"]);
    let kept = organize::list(&other.db, Kind::Tag).unwrap()[0].id;
    let (r, s) = (rules::list(&other.db).unwrap(), saved::list(&other.db).unwrap());
    assert_eq!((r.len(), r[0].label_id, s.len(), s[0].tag_id), (1, kept, 1, Some(kept)), "restored twice, added once");
    let collections = organize::list(&other.db, Kind::Collection).unwrap();
    assert!(collections.iter().any(|c| c.name == "Work" && c.color.as_deref() == Some("#ff8800")));
    assert!(!other.path("library.restore.db").exists());
    assert!(backup::restore(&other.db, &store, &store, &|_, _| {}).is_err());
}

#[test]
fn moving_storage_and_exporting_keep_every_file() {
    let app = App::new(|_| {});
    app.image("in/a.png", 1);
    app.image("in/b.png", 2);
    app.import(app.path("in"));
    let r = backup::relocate(&app.db, &app.path("new"), &|_, _| {}).unwrap();
    assert_eq!((r.done, r.failed.len()), (2, 0), "{:?}", r.failed);
    assert_eq!((files_under(&app.path("new")), files_under(&app.path("store"))), (2, 0));
    let id = app.id("a.png");
    assert!(library::detail(&app.db, id).unwrap().file_exists);
    std::fs::create_dir(app.path("out")).unwrap();
    backup::export(&app.db, &[id], &app.path("out"), &|_, _| {}).unwrap();
    backup::export(&app.db, &[id], &app.path("out"), &|_, _| {}).unwrap();
    assert!(app.path("out/a.png").exists() && app.path("out/a (2).png").exists());
}

#[test]
fn clearing_the_cache_spares_foreign_files() {
    let app = App::new(|_| {});
    app.import(app.image("in/a.png", 1));
    let cache = app.path("cache");
    let thumb = library::thumbnail(&app.db, &cache, app.id("a.png")).unwrap();
    let foreign = thumb.with_file_name("holiday.jpg");
    std::fs::write(&foreign, b"mine").unwrap();
    library::clear_cache(&cache).unwrap();
    assert!(!thumb.exists() && foreign.exists());
    assert!(library::thumbnail(&app.db, &cache, app.id("a.png")).unwrap().exists(), "rebuilt on demand");
}

#[test]
fn watched_folders_import_new_files() {
    let app = App::new(|_| {});
    let dir = app.path("watched");
    std::fs::create_dir(&dir).unwrap();
    let missing = app.path("missing");
    let (_w, problems) =
        screenvault_core::watch::FolderWatcher::start(app.pipeline.clone(), &[dir, missing]).unwrap();
    assert_eq!(problems.len(), 1);
    app.imports.recv_timeout(Duration::from_secs(10)).unwrap();
    app.image("watched/new.png", 3);
    assert_eq!(app.imports.recv_timeout(Duration::from_secs(20)).unwrap().imported, 1);
}

#[test]
fn own_thumbnails_and_copies_are_not_imported_from_a_watched_parent_folder() {
    let app = App::new(|_| {});
    app.import(app.image("in/a.png", 1));
    // The whole data folder is watched, including the cache and the storage folder.
    let thumb = library::thumbnail(&app.db, &app.path("cache"), app.id("a.png")).unwrap();
    assert_eq!(app.import_as(thumb, Origin::Watch).imported, 0);
    assert_eq!(app.import_as(app.dir.path().to_owned(), Origin::Watch).imported, 0);
    assert_eq!(app.names(Query::default()).len(), 1);
}

#[cfg(windows)]
#[test]
fn text_is_recognised_and_searchable() {
    if screenvault_core::ocr::languages().iter().all(|l| !l.tag.starts_with("en")) {
        eprintln!("skipped: English recognition is not installed");
        return;
    }
    let app = App::new(|s| {
        s.ocr_enabled = true;
        s.ocr_language = "en-US".into();
    });
    app.import(fixtures());
    assert_eq!(app.find("NullPointerException"), ["java-error.png"]);
    assert_eq!(app.find("exception userservice"), ["java-error.png"]);
    assert_eq!(app.find("total amount"), ["invoice.png"]);
    assert_eq!(app.find("university schedule"), ["schedule.png"]);
    assert_eq!(app.find("operating systems"), ["schedule.png"]);
    assert_eq!(app.find(POSTER), ["poster.png"], "large dark red title on black");

    // A library read by the first version: one image missed its title, one was corrected by hand.
    let (poster, invoice, schedule) = (app.id("poster.png"), app.id("invoice.png"), app.id("schedule.png"));
    library::set_text(&app.db, schedule, "my own words").unwrap();
    app.db
        .write(|tx| {
            tx.execute("UPDATE screenshots SET ocr_text = '', text_edited = 2 WHERE id = ?1", [poster])?;
            tx.execute("UPDATE screenshots SET ocr_text = 'my note', text_edited = 2 WHERE id = ?1", [invoice])?;
            tx.execute("DELETE FROM settings WHERE key = 'ocr_version'", [])?;
            Ok(())
        })
        .unwrap();
    assert!(app.find(POSTER).is_empty());
    let _restarted = Pipeline::start(app.db.clone(), app.pipeline.settings(), Box::new(|_| {})).unwrap();
    app.settle();
    assert_eq!(app.find(POSTER), ["poster.png"], "read again after the update");
    assert_eq!(app.find("my note"), ["invoice.png"], "corrections survive, even unrecorded ones");
    assert_eq!(app.find("my own words"), ["schedule.png"]);
    assert_eq!(library::queue_outdated_ocr(&app.db).unwrap(), 0, "only once");
}

#[test]
fn qr_codes_are_read_searched_and_offered() {
    let app = App::new(|_| {});
    app.import(fixtures().join("codes.png"));
    let id = app.id("codes.png");
    let facts = library::detail(&app.db, id).unwrap().facts;
    let found: Vec<_> = facts.iter().map(|f| (f.value.as_str(), f.label.as_deref(), f.from_code)).collect();
    assert!(found.contains(&("https://example.com/menu?table=12", None, true)), "{found:?}");
    assert!(found.contains(&("latte42", Some("Cafe Net"), true)), "light on dark: {found:?}");
    assert_eq!(app.find("menu"), ["codes.png"]);
    assert_eq!(app.find("cafe"), ["codes.png"]);
}

#[test]
fn recordings_join_the_library() {
    use screenvault_core::{animation::GifWriter, pipeline::CapturedFrom, settings::VideoQuality, video::VideoWriter};
    let app = App::new(|_| {});
    let frame = |n: u32| -> Vec<u32> { (0..320 * 180).map(|i| if i % 320 / 40 == n { 0xff4400 } else { 0x204060 }).collect() };
    let (mp4, gif) = (app.path("a.mp4"), app.path("a.gif"));
    let mut video = VideoWriter::create(&mp4, 320, 180, 30, VideoQuality::High, true).unwrap();
    let mut animation = GifWriter::create(&gif, 320, 180).unwrap();
    for n in 0..8 {
        video.add(&frame(n), n as u64 * 100).unwrap();
        animation.add(&frame(n), n as u64 * 100).unwrap();
    }
    video.finish(800).unwrap();
    animation.finish(800).unwrap();
    let from = CapturedFrom { title: "Some game".into(), tag: Some(CaptureTag::Program("Game".into())), page: None };
    for file in [&mp4, &gif] {
        let id = app.pipeline.add_recording(file, 800, Some(&from)).unwrap();
        assert!(!file.exists(), "moved into the library");
        app.settle();
        let d = library::detail(&app.db, id).unwrap();
        assert_eq!((d.item.status.as_str(), d.error.as_deref()), ("done", None));
        assert_eq!((d.item.width, d.item.height, d.item.duration), (320, 180, Some(800)));
        assert!(library::thumbnail(&app.db, &app.path("cache"), id).unwrap().exists());
    }
    assert_eq!(app.find("some game").len(), 2);
    // Backups bring them back with everything.
    std::fs::create_dir(app.path("backups")).unwrap();
    let backup = backup::create(&app.db, &app.path("backups"), &|_, _| {}).unwrap();
    let other = App::new(|_| {});
    let restored = backup::restore(&other.db, &other.path("store"), &backup.folder, &|_, _| {}).unwrap();
    assert_eq!((restored.done, restored.failed.len()), (2, 0));
    assert_eq!(other.names(Query { formats: vec!["mp4".into()], ..Default::default() }).len(), 1);
}

#[test]
fn edited_copies_keep_the_original_and_its_labels() {
    let app = App::new(|_| {});
    app.import(app.image("in/shot.png", 3));
    let original = app.id("shot.png");
    let tag = organize::create(&app.db, Kind::Tag, "Work").unwrap();
    organize::assign(&app.db, Kind::Tag, tag, &[original], true).unwrap();
    let before = std::fs::read(library::locate(&app.db, original).unwrap().0).unwrap();
    for name in ["shot (edited).png", "shot (edited) (2).png"] {
        let id = app.pipeline.add_edited(vec![90; 50 * 40 * 4], 50, 40, original).unwrap();
        app.settle();
        let d = library::detail(&app.db, id).unwrap();
        assert_eq!((d.item.filename.as_str(), d.item.width, d.tag_ids), (name, 50, vec![tag]));
    }
    assert_eq!(std::fs::read(library::locate(&app.db, original).unwrap().0).unwrap(), before);
}

#[test]
fn nothing_is_processed_before_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("library.db")).unwrap());
    let pipeline = Pipeline::with_pictures(db, settings(dir.path()), Box::new(|_| {}), None).unwrap();
    pipeline.add_image(vec![120; 60 * 40 * 4], 60, 40, "Capture", None).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(pipeline.progress().unwrap().pending_images, 1, "saved, but left for later");
    pipeline.begin();
    let end = Instant::now() + Duration::from_secs(10);
    while pipeline.progress().unwrap().pending_images > 0 {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn library_follows_its_folder() {
    let app = App::new(|_| {});
    let here = app.dir.path().to_path_buf();
    assert_eq!(moved::follow(&app.db, &here).unwrap(), None, "the first time, nothing moves");
    app.pipeline.settings().save(&app.db).unwrap();
    app.import(app.image("in/a.png", 1));
    let path = || app.db.read(|c| Ok(c.query_row("SELECT file_path FROM screenshots", [], |r| r.get::<_, String>(0))?)).unwrap();
    assert!(Path::new(&path()).starts_with(here.join("store")));

    // As if the drive came back under another letter.
    let there = here.with_file_name(format!("{}-moved", here.file_name().unwrap().to_string_lossy()));
    assert_eq!(moved::follow(&app.db, &there).unwrap(), Some(here.clone()));
    assert!(Path::new(&path()).starts_with(there.join("store")), "{}", path());
    let settings = Settings::load(&app.db, &there).unwrap();
    assert_eq!(settings.storage_dir, there.join("store"));
    assert_eq!(settings.cache_dir, there.join("cache"));
    assert_eq!(moved::follow(&app.db, &there).unwrap(), None, "once is enough");
}

#[cfg(windows)]
#[test]
fn pdfs_are_read_page_by_page() {
    if screenvault_core::ocr::languages().iter().all(|l| !l.tag.starts_with("en")) {
        eprintln!("skipped: English recognition is not installed");
        return;
    }
    // Made of two screenshots, like a scan: its text is only pictures.
    let maker = App::new(|_| {});
    maker.import(fixtures().join("invoice.png"));
    maker.import(fixtures().join("java-error.png"));
    let docs = maker.path("docs");
    std::fs::create_dir_all(&docs).unwrap();
    let ids = [maker.id("invoice.png"), maker.id("java-error.png")];
    screenvault_core::pdf::make(&maker.db, &ids, &docs.join("scan.pdf"), screenvault_core::pdf::PageSize::A4, &|_, _| {})
        .unwrap();

    let app = App::new(|s| {
        s.ocr_enabled = true;
        s.ocr_language = "en-US".into();
    });
    app.import(docs.clone());
    assert!(app.names(Query::default()).is_empty(), "left out while searching PDFs is off");

    let mut settings = app.pipeline.settings();
    settings.search_pdfs = true;
    app.pipeline.update_settings(settings).unwrap();
    app.import(docs.clone());
    assert_eq!(app.find("NullPointerException"), ["scan.pdf"]);
    let page = |text: &str| {
        let q = Query { text: text.into(), ..Default::default() };
        app.search.page(&app.db, &q, None, 10).unwrap().items[0].page
    };
    assert_eq!(page("total amount"), Some(1));
    assert_eq!(page("NullPointerException"), Some(2));
    let (path, format) = library::locate(&app.db, app.id("scan.pdf")).unwrap();
    assert_eq!((path, format.as_str()), (docs.join("scan.pdf"), "pdf"), "searched where it is, not copied");
    let detail = library::detail(&app.db, app.id("scan.pdf")).unwrap();
    assert!(detail.item.width > detail.item.height / 2, "the first page stands for it: {}x{}", detail.item.width, detail.item.height);
}

#[cfg(windows)]
#[test]
fn the_vault_hides_screenshots_until_they_are_taken_out() {
    use screenvault_core::vault;
    let app = App::new(|_| {});
    let original = app.image("desktop/passport.png", 7);
    app.import(original.clone());
    let id = app.id("passport.png");
    library::set_text(&app.db, id, "PASSPORT number X1234567").unwrap();
    let tag = organize::create(&app.db, Kind::Tag, "papers").unwrap();
    organize::assign(&app.db, Kind::Tag, tag, &[id], true).unwrap();
    let (copy, _) = library::locate(&app.db, id).unwrap();
    let bytes = std::fs::read(&copy).unwrap();
    let dir = app.path("Vault");

    assert!(vault::unlock(&app.db, "whatever").is_err(), "no vault yet");
    assert!(vault::create(&app.db, "short").is_err(), "too short");
    let key = vault::create(&app.db, "correct horse").unwrap();
    assert!(vault::create(&app.db, "another one").is_err(), "only one");
    assert!(vault::unlock(&app.db, "wrong horse").is_err());

    let moved = vault::lock(&app.db, &key, &dir, &app.pipeline.settings().cache_dir, &[id]).unwrap();
    assert_eq!((moved.done, moved.failed.len()), (1, 0), "{:?}", moved.failed);
    assert_eq!(moved.originals, std::slice::from_ref(&original), "the user's own file is theirs to delete");
    assert!(!copy.exists(), "ScreenVault's readable copy is wiped");
    assert!(original.exists(), "nothing of the user's is removed without asking");
    assert!(app.find("passport").is_empty() && app.find("X1234567").is_empty(), "out of search");
    assert_eq!(app.names(Query::default()).len(), 0);
    for file in std::fs::read_dir(&dir).unwrap() {
        let data = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!data.windows(4).any(|w| w == b"\x89PNG" || w == b"JFIF"), "no readable picture in the vault");
    }

    let key = vault::unlock(&app.db, "correct horse").unwrap();
    let entries = vault::list(&app.db, &key).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].info.filename, "passport.png");
    assert_eq!(entries[0].info.text.as_deref(), Some("PASSPORT number X1234567"));
    assert_eq!(entries[0].info.tags, ["papers"]);
    assert_eq!(vault::read(&key, &dir, &entries[0].id, false).unwrap(), bytes);
    assert!(!vault::read(&key, &dir, &entries[0].id, true).unwrap().is_empty(), "a thumbnail");
    assert!(vault::read(&key, &dir, "../../library", false).is_err(), "only its own files");

    vault::change_password(&app.db, "correct horse", "battery staple").unwrap();
    assert!(vault::unlock(&app.db, "correct horse").is_err());
    let key = vault::unlock(&app.db, "battery staple").unwrap();
    assert_eq!(vault::list(&app.db, &key).unwrap().len(), 1, "the same key underneath");

    let back = vault::take_out(&app.db, &key, &dir, &app.pipeline.settings().storage_dir, &[entries[0].id.clone()]).unwrap();
    assert_eq!((back.done, back.failed.len()), (1, 0), "{:?}", back.failed);
    app.pipeline.wake();
    app.settle();
    assert_eq!(app.find("X1234567"), ["passport.png"], "searchable again, with its text");
    let id = app.id("passport.png");
    assert_eq!(std::fs::read(library::locate(&app.db, id).unwrap().0).unwrap(), bytes, "exactly the same picture");
    let detail = library::detail(&app.db, id).unwrap();
    assert_eq!(detail.tag_ids, [tag], "with its tag");
    assert_eq!(vault::count(&app.db).unwrap(), 0);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "no encrypted copy left behind");

    let again = vault::lock(&app.db, &key, &dir, &app.pipeline.settings().cache_dir, &[id]).unwrap();
    let entry = vault::list(&app.db, &key).unwrap().remove(0);
    assert_eq!(again.done, 1);
    assert_eq!(vault::delete(&app.db, &dir, &[entry.id]).unwrap(), 1);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn tables_are_read_from_pictures() {
    if screenvault_core::ocr::languages().iter().all(|l| !l.tag.starts_with("en")) {
        eprintln!("skipped: English recognition is not installed");
        return;
    }
    let engine = screenvault_core::ocr::open("en-US").unwrap();
    let read = |name: &str| {
        let img = screenvault_core::imaging::decode(&fixtures().join(name)).unwrap();
        screenvault_core::table::from_words(&engine.words(&img).unwrap())
    };
    let invoice = read("invoice.png");
    assert!(invoice.iter().any(|r| r.len() >= 2 && r[0] == "Wireless keyboard" && r.last().unwrap().contains("49.90")), "{invoice:?}");
    let schedule = read("schedule.png");
    // Lines of text with ordinary spaces: no columns to make, so they stay lines.
    assert!(schedule.iter().any(|r| r.len() == 1 && r[0].contains("Linear Algebra")), "{schedule:?}");
}

#[test]
fn cleanup_suggests_and_spares_what_was_kept() {
    use screenvault_core::cleanup::{self, Reason};
    let app = App::new(|_| {});
    for (name, seed) in [("a/code.png", 1), ("a/twice.png", 2), ("b/twice.png", 2), ("a/gone.png", 3), ("a/old.png", 4), ("a/fav.png", 5)] {
        app.import(app.image(name, seed));
    }
    let names = app.names(Query { sort: Sort::Name, ..Default::default() });
    assert_eq!(names.len(), 6, "{names:?}");
    let ids: Vec<i64> = app.search.page(&app.db, &Query { sort: Sort::Name, ..Default::default() }, None, 10).unwrap().items.iter().map(|i| i.id).collect();
    let by_name = |n: &str| app.id(n);
    let (code, gone, old, fav) = (by_name("code.png"), by_name("gone.png"), by_name("old.png"), by_name("fav.png"));
    // As read from the picture: text the user corrected is spared.
    app.db.write(|tx| Ok(tx.execute("UPDATE screenshots SET ocr_text = 'Your verification code is 482 913' WHERE id = ?1", [code]).map(drop)?)).unwrap();
    library::set_favorite(&app.db, &[fav], true).unwrap();
    let year_ago = screenvault_core::now_ms() - 400 * 86_400_000;
    app.db
        .write(|tx| {
            tx.execute("UPDATE screenshots SET captured_at = ?1 WHERE id IN (?2, ?3, ?4)", rusqlite::params![year_ago, code, old, fav])?;
            Ok(())
        })
        .unwrap();
    std::fs::remove_file(library::locate(&app.db, gone).unwrap().0).unwrap();

    let groups = cleanup::suggest(&app.db, screenvault_core::now_ms()).unwrap();
    let of = |r: Reason| groups.iter().find(|g| g.reason == r).map(|g| g.ids.clone()).unwrap_or_default();
    assert_eq!(of(Reason::Codes), [code]);
    assert_eq!(of(Reason::Missing), [gone]);
    assert_eq!(of(Reason::Old), [old], "the favorite is spared");
    assert_eq!(of(Reason::Copies).len(), 1, "one of the two copies");
    assert!(!groups.iter().any(|g| g.ids.contains(&fav)));
    assert_eq!(ids.len(), 6, "nothing was removed by suggesting");
}

#[cfg(windows)]
#[test]
fn backups_keep_the_vault_locked() {
    use screenvault_core::vault;
    let app = App::new(|_| {});
    app.import(app.image("id-card.png", 9));
    let (dir, cache) = (app.path("Vault"), app.pipeline.settings().cache_dir);
    let key = vault::create(&app.db, "open sesame").unwrap();
    vault::lock(&app.db, &key, &dir, &cache, &[app.id("id-card.png")]).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let report = backup::create(&app.db, parent.path(), &|_, _| {}).unwrap();
    assert_eq!(vault::back_up(&dir, &report.folder).unwrap(), 1);

    let other = App::new(|_| {});
    let other_dir = other.path("Vault");
    assert_eq!(vault::restore(&other.db, &other_dir, &report.folder).unwrap(), (1, 0));
    assert_eq!(vault::restore(&other.db, &other_dir, &report.folder).unwrap(), (0, 0), "not twice");
    let key = vault::unlock(&other.db, "open sesame").unwrap();
    let entries = vault::list(&other.db, &key).unwrap();
    assert_eq!(entries[0].info.filename, "id-card.png");
    assert!(!vault::read(&key, &other_dir, &entries[0].id, false).unwrap().is_empty());

    let third = App::new(|_| {});
    vault::create(&third.db, "different").unwrap();
    assert_eq!(vault::restore(&third.db, &third.path("Vault"), &report.folder).unwrap(), (0, 1), "another vault's");
}

#[test]
fn captures_remember_the_page_they_show() {
    let app = App::new(|_| {});
    let from = CapturedFrom { title: "ScreenVault - GitHub".into(), tag: None, page: Some("https://github.com/yazidha09/ScreenVault".into()) };
    let img = image::DynamicImage::ImageRgb8(pattern(11));
    let id = app.pipeline.add_image(img.to_rgba8().into_raw(), img.width(), img.height(), "Capture", Some(&from)).unwrap();
    app.settle();
    let detail = library::detail(&app.db, id).unwrap();
    assert_eq!(detail.page_url.as_deref(), Some("https://github.com/yazidha09/ScreenVault"));
    let edited = app.pipeline.add_edited(img.to_rgba8().into_raw(), img.width(), img.height(), id).unwrap();
    assert_eq!(library::detail(&app.db, edited).unwrap().page_url, detail.page_url, "the edited copy leads there too");
}
