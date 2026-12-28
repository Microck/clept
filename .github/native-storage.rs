use clept::{
    files::Secret,
    store::{Clip, Index, Kind, Limits, ListCursor, Store},
};
use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
    time::Instant,
};
fn text(body: String) -> Clip {
    Clip {
        kind: Kind::Text,
        size: (0, 0),
        text: body.clone(),
        formats: vec![("text".into(), body.into_bytes())],
    }
}
fn main() {
    let root = PathBuf::from(std::env::var_os("FIXTURE").unwrap());
    assert!(
        root.starts_with(std::env::var_os("RUNNER_TEMP").unwrap())
            && std::env::var("RUNNER_ENVIRONMENT").unwrap() == "github-hosted"
            && root.is_dir()
    );
    let mut secret = Secret([0; 32]);
    io::stdin().read_exact(&mut secret.0).unwrap();
    let mut args = std::env::args().skip(1);
    let total = args.next().unwrap().parse::<usize>().unwrap();
    let size = args.next().unwrap().parse::<usize>().unwrap();
    let dir = root.join(format!("rows-{total}-{size}"));
    let limits = Limits {
        items: total as u64,
        bytes: 500_000_000,
        age_ms: 1 << 40,
    };
    if !dir.exists() {
        let short = Store::open(&root.join("small"), &secret).unwrap();
        fs::create_dir_all(dir.join("clips")).unwrap();
        for n in 0..total {
            let time = 100000 + n as u64;
            let body = format!("note {n:05} {}", "x".repeat(size));
            short
                .save(&text(body), time, Limits { items: 1, ..limits })
                .unwrap();
            let name = format!("clips/{time:012x}.clip");
            fs::rename(root.join("small").join(&name), dir.join(name)).unwrap();
        }
        let _ = Store::open(&dir, &secret).unwrap();
    }
    let started = Instant::now();
    let store = Store::open(&dir, &secret).unwrap();
    let ready = started.elapsed().as_micros();
    let mut cursor = ListCursor::default();
    let mut stamp = 0;
    for n in 0..5 {
        let start = Instant::now();
        let bytes = cursor.refresh(&store).unwrap().unwrap();
        let read = start.elapsed().as_micros();
        let count = bytes.len();
        let checked = Instant::now();
        let index = Index::from_bytes(bytes);
        let parsed = checked.elapsed().as_micros();
        assert_eq!(index.matches().len(), total);
        assert!(index.row(index.matches()[0]).preview.starts_with("note "));
        let start = Instant::now();
        assert!(cursor.refresh(&store).unwrap().is_none());
        let again = start.elapsed().as_micros();
        let next = index.row(index.matches()[1]);
        let hash = next.hash;
        let latest = index.row(index.matches()[0]);
        stamp = stamp.max(latest.time) + 1;
        let start = Instant::now();
        store.promote(hash, stamp, limits).unwrap();
        let write = start.elapsed().as_micros();
        println!("{n} {count} {ready} {read} {parsed} {again} {write}");
    }
}
