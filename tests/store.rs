//! The Blood core through its C interface, on real files.

use clept::files::{self, Secret};
use clept::store::{Change, Clip, Error, Index, Kind, Limits, ListCursor, Store};

const LIMITS: Limits = Limits { items: 500, bytes: 200_000_000, age_ms: 1 << 40 };
const SECRET: Secret = Secret([7; 32]);

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("clept-test-{}-ñ {name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn text(text: &str) -> Clip {
    Clip {
        kind: Kind::Text,
        size: (0, 0),
        text: text.into(),
        formats: vec![("text".into(), text.into())],
    }
}

fn previews(store: &Store, query: &str) -> Vec<String> {
    let index = Index::from_bytes(store.list().unwrap());
    index.search(query).into_iter().map(|at| index.row(at).preview.to_owned()).collect()
}

#[test]
fn editing_a_search_matches_a_fresh_search() {
    let store = Store::memory();
    for word in [
        "maple app", "yellow apple", "green pineapple", "apricot", "green tea", "ΟΔΟΣ Α", "日本語", "green apple 日本語", "cab aaaba",
    ] {
        store.save(text(word), 1, LIMITS).unwrap();
    }
    let mut index = Index::from_bytes(store.list().unwrap());
    for query in [
        "a", "ap", "app", "app ", "app g", "app gre", "app greens", "app gre", "gr", "GR", "",
        "green ", "green  a", "green  ap", "green  app 日", "green  app 日本", "green  app", "green apple ", "green apple yellow",
        "CAB a", "CAB aa", "CAB aab", "CAB aaba", "CAB aaba", "CAB aabax",
        "aa", "aab", "aaba c", "aaba ca", "aaba cab", "aaba  ", "aaba   cab", "aaba", "aaba cab",
        "ΟΔΟΣ", "ΟΔΟΣ Α", "日", "日本", "  ", "",
    ] {
        index.filter(query);
        assert_eq!(index.matches(), index.search(query), "{query:?}");
    }
    index.filter("app");
    let gone = index.hash(index.matches()[0]);
    index.retain(|hash| hash != gone);
    // The old hit positions are gone. The "le" in "maple app" cannot complete "app".
    for query in ["apple", "a", ""] {
        index.filter(query);
        assert_eq!(index.matches(), index.search(query), "{query:?}");
        assert!(index.matches().iter().all(|&at| index.hash(at) != gone));
    }
}

#[test]
fn search_extends_past_the_preview_and_keeps_its_original_spelling() {
    let store = Store::memory();
    let prefix = format!("{}語", "a".repeat(255));
    let long = format!("{prefix}later words");
    for (time, body) in ["plain text", "  Café\nMÜNCHEN ", &long, "  \t\n"].into_iter().enumerate() {
        store.save(text(body), time as u64 + 1, LIMITS).unwrap();
    }
    assert_eq!(previews(&store, "PLAIN"), ["plain text"]);
    assert_eq!(previews(&store, "café münchen"), ["Café MÜNCHEN"]);
    assert_eq!(previews(&store, "cafe munchen"), ["Café MÜNCHEN"]);
    assert_eq!(previews(&store, "\n"), ["", "Café MÜNCHEN"]);
    assert_eq!(previews(&store, "a語la WORDS"), [prefix]);
}

#[test]
fn each_window_receives_only_new_lists_including_changes_from_another_process() {
    let dir = folder("list updates");
    let reader = Store::open(&dir, &SECRET).unwrap();
    let writer = Store::open(&dir, &SECRET).unwrap();
    let mut window = ListCursor::default();
    let limits = Limits { items: 1, ..LIMITS };
    let memory = Store::memory();
    for (store, changed) in [(&reader, &writer), (&memory, &memory)] {
        assert_eq!(window.refresh(store).unwrap(), Some(store.list().unwrap()));
        for word in ["apple", "grape"] {
            changed.save(text(word), 1, limits).unwrap();
            let bytes = window.refresh(store).unwrap().unwrap();
            assert_eq!(window.refresh(store).unwrap(), None);
            assert_eq!(ListCursor::default().refresh(store).unwrap(), Some(bytes.clone()));
            let index = Index::from_bytes(bytes);
            let row = index.row(index.search("")[0]);
            assert_eq!(row.preview, word);
            changed.change(&[row.hash], Change::Pin).unwrap();
            assert!(Index::from_bytes(window.refresh(store).unwrap().unwrap()).row(16).pinned);
            changed.change(&[row.hash], Change::Unpin).unwrap();
            assert!(window.refresh(store).unwrap().is_some());
        }
        changed.clear().unwrap();
        assert_eq!(window.refresh(store).unwrap(), Some(store.list().unwrap()));
        assert!(window.refresh(store).unwrap().is_none());
    }
    // Neither a failed read nor a bad authentication tag may hide a clip or its pin.
    window.refresh(&reader).unwrap();
    writer.save(text("kept"), 21, limits).unwrap();
    let hash = Index::from_bytes(writer.list().unwrap()).hash(16);
    writer.change(&[hash], Change::Pin).unwrap();
    let expected = writer.list().unwrap();
    let path = dir.join("index");
    let mut damaged = std::fs::read(&path).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    for contents in [Some(damaged), Some(b"broken".to_vec()), None] {
        match contents {
            Some(bytes) => std::fs::write(&path, bytes).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
        assert_eq!(window.refresh(&reader).unwrap().unwrap(), expected);
        assert!(window.refresh(&reader).unwrap().is_none());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_clip_comes_back_as_it_went_in() {
    let dir = folder("round trip");
    let store = Store::open(&dir, &SECRET).unwrap();
    let picture = Clip {
        kind: Kind::Image,
        size: (640, 480),
        text: String::new(),
        formats: vec![("png".into(), (0..300_000u32).map(|n| n as u8).collect()), ("html".into(), vec![])],
    };
    store.save(picture.clone(), 1000, LIMITS).unwrap();
    store.save(text("Añadir más\n café"), 2000, LIMITS).unwrap();

    let index = Index::from_bytes(store.list().unwrap());
    let rows: Vec<_> = index.search("").into_iter().map(|at| index.row(at)).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].preview, "Añadir más café");
    assert_eq!((rows[1].kind, rows[1].size), (Kind::Image, (640, 480)));
    assert_eq!(store.read(rows[1].hash).unwrap(), picture);
    store.with_image(rows[1].hash, rows[1].time, false, |png| assert_eq!(png, picture.formats[0].1)).unwrap();
    assert_eq!(store.with_image(rows[0].hash, rows[0].time, false, |_| ()), Err(Error::Missing));

    store.change(&[rows[0].hash], Change::Pin).unwrap();
    store.clear().unwrap();
    assert_eq!(previews(&store, ""), ["Añadir más café"]);
    assert_eq!(store.read(rows[1].hash), Err(Error::Missing));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pasting_keeps_every_format_in_its_original_order() {
    let store = Store::memory();
    for lengths in [[0, 0, 0], [65, 20, 1], [1, 65, 1], [20, 65, 65], [8, 24, 1024]] {
        let mut clip = text("formatted");
        clip.formats = ["text", "html", "rtf"].into_iter().zip(lengths)
            .map(|(name, len)| (name.into(), vec![name.as_bytes()[0]; len]))
            .collect();
        store.save(clip.clone(), 123, LIMITS).unwrap();
        let hash = Index::from_bytes(store.list().unwrap()).hash(16);
        assert_eq!(store.read(hash).unwrap(), clip);
    }
}

#[test]
fn an_image_with_other_formats_uses_only_its_first_payload() {
    let dir = folder("picture formats");
    let high = (1u64 << 48) + 71;
    for store in [Store::memory(), Store::open(&dir, &SECRET).unwrap()] {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.write_header().unwrap().write_image_data(&[90, 60, 30, 10, 20, 0]).unwrap();
        let clip = Clip {
            kind: Kind::Image, size: (2, 1), text: "📷".into(),
            formats: vec![("png".into(), png), ("html".into(), vec![241; 100_000])],
        };
        store.save(clip.clone(), high, LIMITS).unwrap();
        let hash = Index::from_bytes(store.list().unwrap()).row(16).hash;
        store.change(&[hash], Change::Pin).unwrap();
        let small = store.with_image(hash, high, true, |bytes| {
            // A paste can read the original while the preview is being decoded.
            assert_eq!(store.read(hash).unwrap(), clip);
            assert_eq!(bytes, clip.formats[0].1);
            clept::preview::preview(bytes, (1, 1), || false).unwrap()
        }).unwrap();
        assert_eq!(small.rgba, [50, 40, 15, 255]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_stale_preview_never_shows_a_different_image() {
    let dir = folder("image positions");
    let reader = Store::open(&dir, &SECRET).unwrap();
    let writer = Store::open(&dir, &SECRET).unwrap();
    let picture = |pixel| Clip {
        kind: Kind::Image, size: (1, 1), text: String::new(), formats: vec![("png".into(), vec![pixel])],
    };
    writer.save(picture(1), 1000, LIMITS).unwrap();
    let hash = Index::from_bytes(reader.list().unwrap()).row(16).hash;
    writer.change(&[hash], Change::Pin).unwrap();
    assert!(reader.with_image(hash, 1000, false, |_| ()).is_err());
    reader.with_image(hash, 1000, true, |bytes| assert_eq!(bytes, [1])).unwrap();
    writer.change(&[hash], Change::Remove).unwrap();
    writer.save(picture(2), 1000, LIMITS).unwrap();
    assert_eq!(reader.with_image(hash, 1000, false, |_| ()), Err(Error::Missing));
    let new_hash = Index::from_bytes(reader.list().unwrap()).row(16).hash;
    reader.with_image(new_hash, 1000, false, |bytes| assert_eq!(bytes, [2])).unwrap();
    let file = dir.join("clips").join(format!("{:012x}.clip", 1000));
    let mut bad = std::fs::read(&file).unwrap();
    bad[25] ^= 1;
    std::fs::write(file, bad).unwrap();
    assert_eq!(reader.with_image(new_hash, 1000, false, |_| ()), Err(Error::Io));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn many_writers_lose_nothing() {
    let dir = folder("writers");
    Store::open(&dir, &SECRET).unwrap();
    std::thread::scope(|scope| {
        for writer in 0..4 {
            let dir = &dir;
            scope.spawn(move || {
                let store = Store::open(dir, &SECRET).unwrap();
                for n in 0..25 {
                    store.save(text(&format!("writer {writer} clip {n}")), 1000 + n, LIMITS).unwrap();
                }
            });
        }
    });
    let store = Store::open(&dir, &SECRET).unwrap();
    assert_eq!(previews(&store, "").len(), 100);
    // Words match anywhere, so 7 finds 17 too.
    assert_eq!(previews(&store, "clip 7 WRITER 2"), ["writer 2 clip 17", "writer 2 clip 7"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selected_clips_change_together_even_if_one_is_gone_or_locked() {
    let dir = folder("selection");
    let store = Store::open(&dir, &SECRET).unwrap();
    for n in 1..=6 {
        store.save(text(&format!("clip {n}")), n * 1000, LIMITS).unwrap();
    }
    let before = store.list().unwrap();
    let index = Index::from_bytes(before.clone());
    let hash = |n| index.hash(index.search(&format!("clip {n}"))[0]);
    store.change(&[], Change::Remove).unwrap();
    assert_eq!(store.list().unwrap(), before);
    store.change(&[hash(1), hash(5)], Change::Pin).unwrap();
    store.change(&[hash(3)], Change::Remove).unwrap();
    assert_eq!(store.change(&[hash(3), hash(5), hash(5)], Change::Remove), Err(Error::Missing));

    let stuck = dir.join("clips").join(format!("{:012x}.clip", 4000));
    std::fs::remove_file(&stuck).unwrap();
    std::fs::create_dir_all(stuck.join("busy")).unwrap();
    assert_eq!(store.change(&[hash(2), hash(4), hash(6)], Change::Remove), Err(Error::Io));
    assert_eq!(previews(&store, ""), ["clip 4", "clip 1"]);
    assert_eq!(std::fs::read_dir(dir.join("pins")).unwrap().count(), 1);
    std::fs::remove_dir_all(&stuck).unwrap();
    store.clear().unwrap();
    assert_eq!(previews(&Store::open(&dir, &SECRET).unwrap(), ""), ["clip 1"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clearing_goes_on_past_a_file_that_will_not_go() {
    let dir = folder("stuck");
    let store = Store::open(&dir, &SECRET).unwrap();
    for n in 1..=3 {
        store.save(text(&format!("clip {n}")), n * 1000, LIMITS).unwrap();
    }
    // A folder that is not empty stands in for a file another program holds open.
    let clips = dir.join("clips");
    let stuck = clips.join(format!("{:012x}.clip", 2000));
    std::fs::remove_file(&stuck).unwrap();
    std::fs::create_dir_all(stuck.join("busy")).unwrap();

    assert_eq!(store.clear(), Err(Error::Io));
    assert_eq!(previews(&store, ""), ["clip 2"]);
    assert_eq!(std::fs::read_dir(&clips).unwrap().count(), 1);

    std::fs::remove_dir_all(&stuck).unwrap();
    store.clear().unwrap();
    assert!(previews(&store, "").is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clear_since_removes_only_recent_unpinned_clips_on_disk_and_in_memory() {
    let dir = folder("clear-since");
    let disk = Store::open(&dir, &SECRET).unwrap();
    let memory = Store::memory();
    for store in [&disk, &memory] {
        // No-op on empty store.
        store.clear_since(10_000).unwrap();
        for (label, time) in [
            ("old 1", 1_000),
            ("old pinned", 2_000),
            ("just before", 2_999),
            ("at boundary", 3_000),
            ("recent pinned", 4_000),
            ("recent 1", 5_000),
            ("recent 2", 6_000),
        ] {
            store.save(text(label), time, LIMITS).unwrap();
        }
        let index = Index::from_bytes(store.list().unwrap());
        let hash = |label| index.hash(index.search(label)[0]);
        store.change(&[hash("old pinned"), hash("recent pinned")], Change::Pin).unwrap();

        let mut cursor = ListCursor::default();
        assert!(cursor.refresh(store).unwrap().is_some());

        // Cutoff after every clip is a no-op.
        store.clear_since(9_000).unwrap();
        assert_eq!(
            previews(store, ""),
            ["recent 2", "recent 1", "recent pinned", "at boundary", "just before", "old pinned", "old 1"]
        );

        // Removes boundary and newer unpinned clips while preserving pins and older clips.
        store.clear_since(3_000).unwrap();
        assert!(cursor.refresh(store).unwrap().is_some());
        assert_eq!(previews(store, ""), ["recent pinned", "just before", "old pinned", "old 1"]);
        assert_eq!(store.read(hash("at boundary")), Err(Error::Missing));
        assert_eq!(store.read(hash("recent 1")), Err(Error::Missing));
        assert_eq!(store.read(hash("recent 2")), Err(Error::Missing));
        assert_eq!(store.read(hash("recent pinned")).unwrap(), text("recent pinned"));
        assert_eq!(store.read(hash("just before")).unwrap(), text("just before"));
    }
    assert_eq!(std::fs::read_dir(dir.join("clips")).unwrap().count(), 2);
    assert_eq!(std::fs::read_dir(dir.join("pins")).unwrap().count(), 2);
    let reopened = Store::open(&dir, &SECRET).unwrap();
    assert_eq!(previews(&reopened, ""), ["recent pinned", "just before", "old pinned", "old 1"]);

    // Continues past a stuck file while still removing other recent clips.
    reopened.save(text("stuck recent"), 7_000, LIMITS).unwrap();
    reopened.save(text("removable recent"), 8_000, LIMITS).unwrap();
    let stuck = dir.join("clips").join(format!("{:012x}.clip", 7_000));
    std::fs::remove_file(&stuck).unwrap();
    std::fs::create_dir_all(stuck.join("busy")).unwrap();
    assert_eq!(reopened.clear_since(7_000), Err(Error::Io));
    assert_eq!(previews(&reopened, ""), ["stuck recent", "recent pinned", "just before", "old pinned", "old 1"]);
    std::fs::remove_dir_all(&stuck).unwrap();
    reopened.clear_since(7_000).unwrap();
    assert_eq!(previews(&reopened, ""), ["recent pinned", "just before", "old pinned", "old 1"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn files_on_disk_give_nothing_away() {
    let dir = folder("sealed");
    let store = Store::open(&dir, &SECRET).unwrap();
    store.save(text("correct horse"), 1000, LIMITS).unwrap();
    store.save(text("battery staple"), 2000, LIMITS).unwrap();
    store.change(&[Index::from_bytes(store.list().unwrap()).row(16).hash], Change::Pin).unwrap();
    let all = |dir: &std::path::Path| std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect::<Vec<_>>();
    let written: Vec<_> = [dir.clone(), dir.join("clips"), dir.join("pins")]
        .iter()
        .flat_map(|dir| all(dir))
        .filter(|path| path.is_file())
        .collect();
    // Two clips, the index and the lock.
    assert_eq!(written.len(), 4);
    for path in written {
        let bytes = std::fs::read(&path).unwrap();
        for secret in ["horse", "staple", "text", "CLP1", "CLX3"] {
            assert!(!bytes.windows(secret.len()).any(|part| part == secret.as_bytes()), "{secret} is in {}", path.display());
        }
    }

    // A changed byte is noticed, and so is another key. The files stay for whoever has the right one.
    let clip = dir.join("clips").join(format!("{:012x}.clip", 1000));
    let good = std::fs::read(&clip).unwrap();
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    std::fs::write(&clip, bad).unwrap();
    assert_eq!(store.read(Index::from_bytes(store.list().unwrap()).row(first_unpinned(&store)).hash), Err(Error::Io));
    std::fs::write(&clip, good).unwrap();
    assert!(previews(&Store::open(&dir, &Secret([8; 32])).unwrap(), "").is_empty());
    assert_eq!(previews(&Store::open(&dir, &SECRET).unwrap(), ""), ["battery staple", "correct horse"]);

    assert_eq!(files::count_in(&dir), 2);
    files::delete_all_in(&dir).unwrap();
    assert_eq!(files::count_in(&dir), 0);
    assert!(!dir.exists());
}

fn first_unpinned(store: &Store) -> u32 {
    let index = Index::from_bytes(store.list().unwrap());
    index.search("").into_iter().find(|&at| !index.row(at).pinned).unwrap()
}

#[test]
fn a_history_in_memory_works_the_same() {
    let store = Store::memory();
    for n in 1..=4 {
        store.save(text(&format!("clip {n}")), n * 1000, Limits { items: 3, ..LIMITS }).unwrap();
    }
    assert_eq!(previews(&store, ""), ["clip 4", "clip 3", "clip 2"]);
    let index = Index::from_bytes(store.list().unwrap());
    let third = index.row(index.search("clip 3")[0]).hash;
    store.change(&[third], Change::Pin).unwrap();
    assert_eq!(store.read(third).unwrap(), text("clip 3"));
    store.change(&[third], Change::Unpin).unwrap();
    store.change(&[third], Change::Remove).unwrap();
    assert_eq!(store.read(third), Err(Error::Missing));
    store.clear().unwrap();
    assert!(previews(&store, "").is_empty());
    assert!(previews(&Store::memory(), "").is_empty());
}

#[test]
fn prefix_bytes_is_accepted_by_blood_core_and_matches_leading_rows() {
    let store = Store::memory();
    for n in 1..=10 {
        let clip = if n % 3 == 0 {
            Clip { kind: Kind::Image, size: (64, 32), text: String::new(), formats: vec![("png".into(), vec![n as u8; 8])] }
        } else {
            text(&format!("item {n}"))
        };
        store.save(clip, n * 100, LIMITS).unwrap();
    }
    let full = store.list().unwrap();
    assert!(Index::prefix_bytes(&full, 10, false).is_none());
    let prefix = Index::prefix_bytes(&full, 4, false).expect("10 > 4");
    let full_idx = Index::from_bytes(full.clone());
    let pref_idx = Index::from_bytes(prefix);
    assert_eq!(pref_idx.matches().len(), 4);
    for at in 0..4 {
        assert_eq!(pref_idx.row(pref_idx.matches()[at]), full_idx.row(full_idx.matches()[at]));
    }
    let imgs = Index::first_page_images(&full, 420.0, false);
    assert_eq!(imgs.len(), 3);
    assert_eq!(imgs[0].0, full_idx.row(full_idx.matches()[1]).hash);

    // Pin the oldest image (row 7) and verify prefix_bytes + first_page_images honor pins_on_top.
    let oldest_img = full_idx.row(full_idx.matches()[7]).hash;
    store.change(&[oldest_img], Change::Pin).unwrap();
    let full_pinned = store.list().unwrap();
    let mut full_ordered = Index::from_bytes(full_pinned.clone());
    full_ordered.set_pins_on_top(true);
    let pinned_prefix = Index::prefix_bytes(&full_pinned, 4, true).expect("10 > 4");
    let mut pref_ordered = Index::from_bytes(pinned_prefix);
    pref_ordered.set_pins_on_top(true);
    assert_eq!(pref_ordered.matches().len(), 4);
    for at in 0..4 {
        assert_eq!(pref_ordered.row(pref_ordered.matches()[at]), full_ordered.row(full_ordered.matches()[at]));
    }
    let pinned_imgs = Index::first_page_images(&full_pinned, 420.0, true);
    assert_eq!(pinned_imgs[0].0, oldest_img);
    assert!(pinned_imgs[0].2);
}

#[test]
fn pasting_moves_the_encrypted_file_and_keeps_the_same_limits_as_copying() {
    let dir = folder("paste");
    let store = Store::open(&dir, &SECRET).unwrap();
    let reference = Store::memory();
    let mut rich = text("one");
    rich.formats.push(("html".into(), b"<b>one</b>".to_vec()));
    let mut hashes = Vec::new();
    for (time, clip) in [(1, rich.clone()), (2, text("two")), (3, text("three")), (4, text("four"))] {
        store.save(clip.clone(), time, LIMITS).unwrap();
        reference.save(clip, time, LIMITS).unwrap();
        hashes.push(Index::from_bytes(store.list().unwrap()).row(16).hash);
    }
    for history in [&store, &reference] {
        history.change(&[hashes[0]], Change::Pin).unwrap();
    }
    let encrypted = std::fs::read(dir.join("pins/000000000001.clip")).unwrap();
    for (i, time, limits) in [
        (0, 2, LIMITS),
        (1, 6, Limits { items: 2, ..LIMITS }),
        (1, 6, LIMITS),
        (0, 12, Limits { age_ms: 5, ..LIMITS }),
    ] {
        let clip = reference.read(hashes[i]).unwrap();
        reference.save(clip, time, limits).unwrap();
        store.promote(hashes[i], time, limits).unwrap();
        assert_eq!(store.list().unwrap(), reference.list().unwrap());
    }
    assert_eq!(std::fs::read(dir.join("pins/00000000000c.clip")).unwrap(), encrypted);
    let reopened = Store::open(&dir, &SECRET).unwrap();
    assert_eq!(reopened.read(hashes[0]).unwrap(), rich);
    assert_eq!(reopened.list().unwrap(), reference.list().unwrap());
    store.change(&[hashes[0]], Change::Remove).unwrap();
    reopened.promote(hashes[0], 13, LIMITS).unwrap();
    assert!(previews(&store, "").is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn neighbours_are_joined_for_pasting() {
    let picture = Clip { kind: Kind::Image, size: (1, 1), text: String::new(), formats: vec![("png".into(), vec![1])] };
    let files = |path: &str| Clip { kind: Kind::Files, formats: vec![("files".into(), path.into())], ..text(path) };
    let mut rich = text("a");
    rich.formats.push(("html".into(), b"<b>a</b>".to_vec()));

    assert_eq!(Clip::joined(vec![rich.clone()]), [rich.clone()]);
    let joined = Clip::joined(vec![rich, text("b"), picture.clone(), picture.clone(), files("x"), files("y"), text("c")]);
    let first = |clip: &Clip| String::from_utf8(clip.formats[0].1.clone()).unwrap();
    assert_eq!(joined.iter().map(|clip| clip.kind).collect::<Vec<_>>(), [Kind::Text, Kind::Image, Kind::Image, Kind::Files, Kind::Text]);
    assert_eq!(first(&joined[0]).lines().collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(joined[0].formats.len(), 1);
    assert_eq!(first(&joined[3]), "x\ny");
    assert_eq!(joined[3].size.0, 0);

    let f1 = Clip { kind: Kind::Files, size: (2, 0), text: "a, b".into(), formats: vec![("files".into(), b"/a\n/b".to_vec())] };
    let f2 = Clip { kind: Kind::Files, size: (1, 0), text: "c".into(), formats: vec![("files".into(), b"/c".to_vec())] };
    let joined_files = Clip::joined(vec![f1, f2]);
    assert_eq!(joined_files.len(), 1);
    assert_eq!(joined_files[0].size.0, 3);
    assert_eq!(joined_files[0].text, "a, b\nc");

    let empty = Clip { kind: Kind::Text, size: (0, 0), text: String::new(), formats: vec![] };
    assert_eq!(Clip::joined(vec![empty.clone(), empty]).len(), 2);
}

#[test]
#[cfg(unix)]
fn a_newline_in_a_file_name_cannot_stand_in_for_a_missing_clip() {
    let dir = folder("newlines");
    let store = Store::open(&dir, &SECRET).unwrap();
    store.save(text("missing"), 1, LIMITS).unwrap();
    store.save(text("still here"), 2, LIMITS).unwrap();
    let clips = dir.join("clips");
    std::fs::rename(clips.join("000000000001.clip"), clips.join("other\n000000000001.clip")).unwrap();

    let reopened = Store::open(&dir, &SECRET).unwrap();
    assert_eq!(previews(&reopened, ""), ["still here"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reopening_after_a_crash_finds_extra_clips_and_pins() {
    let dir = folder("stale-index");
    let store = Store::open(&dir, &SECRET).unwrap();
    store.save(text("one"), 1, LIMITS).unwrap();
    let earlier = std::fs::read(dir.join("index")).unwrap();
    store.save(text("two"), 2, LIMITS).unwrap();
    let two = Index::from_bytes(store.list().unwrap()).hash(16);
    store.change(&[two], Change::Pin).unwrap();
    store.save(text("three"), 3, LIMITS).unwrap();
    let expected = store.list().unwrap();

    // Both folders have more files than the last index on disk knew about.
    std::fs::write(dir.join("index"), earlier).unwrap();
    let reopened = Store::open(&dir, &SECRET).unwrap();
    assert_eq!(reopened.list().unwrap(), expected);
    assert_eq!(reopened.read(two).unwrap(), text("two"));

    std::fs::remove_file(dir.join("clips/000000000001.clip")).unwrap();
    let shorter = Store::open(&dir, &SECRET).unwrap();
    assert_eq!(previews(&shorter, ""), ["three", "two"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn malformed_index_and_high_timestamps_are_handled_safely() {
    for bad in [
        vec![],
        vec![0; 4],
        vec![0; 7],
        b"CLX2\xff\xff\xff\xff\x00\x00\x00\x00\x00\x00\x00\x00".to_vec(),
        b"CLX3\xff\xff\xff\xff\x00\x00\x00\x00\x00\x00\x00\x00".to_vec(),
        b"XXXX\xff\xff\xff\x7f\x00\x00\x00\x00\x00\x00\x00\x00".to_vec(),
    ] {
        assert!(Index::from_bytes(bad).search("anything").is_empty());
    }

    let dir = folder("high-time");
    let store = Store::open(&dir, &SECRET).unwrap();
    let high = (1u64 << 48) + 42;
    let clip = text("future clip");
    store.save(clip.clone(), high, LIMITS).unwrap();
    let reopened = Store::open(&dir, &SECRET).unwrap();
    let index = Index::from_bytes(reopened.list().unwrap());
    let rows = index.search("");
    assert_eq!(rows.len(), 1);
    assert_eq!(index.row(rows[0]).time, high);
    reopened.save(clip.clone(), high, LIMITS).unwrap();
    assert_eq!(reopened.read(index.row(rows[0]).hash).unwrap(), clip);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Proves `core/src/clip.blood::fold_latin` and `src/search.rs::fold_latin` stay in lockstep
/// across every Latin-1 Supplement (U+00C0..=U+00FF) and Latin Extended-A (U+0100..=U+017F)
/// codepoint plus decomposed NFD combining marks, and that `match_ranges` / `match_ranges_utf16`
/// stay aligned with Blood search hits.
#[test]
fn accent_folding_parity_between_blood_and_rust() {
    use clept::search::{fold, match_ranges, match_ranges_utf16};

    let store = Store::memory();
    let roomy = Limits { items: 512, bytes: 1 << 20, age_ms: 100_000 };
    let mut time = 1_000u64;
    let mut cases = Vec::new();
    for cp in (0x00C0u32..=0x00FF).chain(0x0100..=0x017F) {
        let ch = char::from_u32(cp).unwrap();
        let token = format!("k{cp:04x}{ch}z");
        store.save(text(&token), time, roomy).unwrap();
        time += 1;
        let folded = fold(&token);
        cases.push((token, folded));
    }
    let nfd = "nfd_cafe\u{0301}_pin\u{0303}ata_u\u{0308}ber".to_string();
    store.save(text(&nfd), time, roomy).unwrap();
    let nfd_folded = fold(&nfd);
    cases.push((nfd, nfd_folded));

    let index = Index::from_bytes(store.list().unwrap());
    for (original, folded_query) in &cases {
        let hits = index.search(folded_query);
        assert_eq!(hits.len(), 1, "Blood/Rust fold mismatch for {original:?} -> {folded_query:?}");
        let preview = index.row(hits[0]).preview;
        assert_eq!(preview, original);
        let ranges = match_ranges(preview, folded_query);
        assert_eq!(ranges, vec![0..preview.len()], "match_ranges mismatch for {original:?}");
        let r16 = match_ranges_utf16(preview, folded_query);
        assert_eq!(r16, vec![0..preview.encode_utf16().count()], "UTF-16 range mismatch for {original:?}");
    }
}

/// `cargo test --release -- --ignored --nocapture` prints how long 10,000 clips take.
#[test]
#[ignore = "a measurement"]
fn ten_thousand_clips() {
    let dir = folder("many");
    let store = Store::open(&dir, &SECRET).unwrap();
    // Each save rewrites the index, so these are saved where it stays short, then moved over.
    let staging = folder("staging");
    let short = Store::open(&staging, &SECRET).unwrap();
    for n in 0..9_999u64 {
        let body = format!("clip number {n} https://example.com/{n} {}", "lorem ipsum dolor ".repeat(n as usize % 20));
        short.save(text(&body), 1000 + n, Limits { items: 1, ..LIMITS }).unwrap();
        for file in std::fs::read_dir(staging.join("clips")).unwrap().map(Result::unwrap) {
            std::fs::rename(file.path(), dir.join("clips").join(file.file_name())).unwrap();
        }
    }
    std::fs::remove_dir_all(staging).unwrap();
    let time = |what: &str, run: &mut dyn FnMut()| {
        let start = std::time::Instant::now();
        run();
        println!("{what}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
    };
    let roomy = Limits { items: 10_000, ..LIMITS };
    time("open and rebuild the index", &mut || drop(Store::open(&dir, &SECRET).unwrap()));
    time("open", &mut || drop(Store::open(&dir, &SECRET).unwrap()));
    time("save", &mut || store.save(text("one more"), 90_000, roomy).unwrap());
    time("list", &mut || drop(Index::from_bytes(store.list().unwrap())));
    let mut window = ListCursor::default();
    let mut index = Index::from_bytes(window.refresh(&store).unwrap().unwrap());
    time("list, unchanged", &mut || assert!(window.refresh(&store).unwrap().is_none()));
    time("search, no query", &mut || assert_eq!(index.search("").len(), 10_000));
    time("search, one word", &mut || assert_eq!(index.search("9998").len(), 1));
    time("search, no match", &mut || assert_eq!(index.search("ipsum zzz").len(), 0));
    index.filter("999");
    time("search, last digit", &mut || {
        index.filter("9998");
        assert_eq!(index.matches().len(), 1);
    });
    let image = Clip {
        kind: Kind::Image, size: (640, 360), text: String::new(), formats: vec![("png".into(), vec![23; 30_000])],
    };
    store.save(image.clone(), 100_000, roomy).unwrap();
    let hash = Index::from_bytes(store.list().unwrap()).row(16).hash;
    time("read image by hash", &mut || assert_eq!(store.read(hash).unwrap(), image));
    time("read image by row", &mut || {
        store.with_image(hash, 100_000, false, |bytes| assert_eq!(bytes, image.formats[0].1)).unwrap();
    });
    std::fs::remove_dir_all(dir).unwrap();
}
