//! Fills Clept's own history with made-up clips, to try it on a long one. Set CLEPT_DIR first:
//! `cargo run --release --example seed -- <count>`

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn main() {
    use clept::store::{Change, Clip, Index, Kind, Limits, Store};

    const LINES: [&str; 8] = [
        "https://example.com/articles/2026/12/a-longer-address-than-fits?page=",
        "Can you send me the invoice before Friday? Order ",
        "cargo build --release --target x86_64-pc-windows-msvc # ",
        "SELECT id, name\n  FROM customers\n WHERE id = ",
        "Calle de Alcalá, ",
        "日本語のテキスト ",
        "👩‍👩‍👧 family photo ",
        "+34 600 000 ",
    ];

    let dir = std::env::var_os("CLEPT_DIR").expect("set CLEPT_DIR to a folder for this");
    let count: u64 = std::env::args().nth(1).and_then(|count| count.parse().ok()).expect("usage: seed <count>");
    let secret = clept::key::load().unwrap().unwrap_or_else(|| clept::key::create().unwrap());
    let store = Store::open(&std::path::Path::new(&dir).join("history"), &secret).unwrap();
    let limits = Limits { items: u64::MAX, bytes: u64::MAX, age_ms: u64::MAX };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    for i in 0..count {
        let text = format!("{}{i}", LINES[i as usize % LINES.len()]);
        // Every tenth clip is a picture, a gradient in its own colour.
        let clip = if i % 10 == 9 {
            let size = (1280u32, 720u32);
            let mut png = Vec::new();
            let mut encoder = png::Encoder::new(&mut png, size.0, size.1);
            encoder.set_color(png::ColorType::Rgb);
            let pixels: Vec<u8> = (0..size.0 * size.1).flat_map(|at| [(at % size.0 / 5) as u8, (i * 37) as u8, (at / size.0 / 3) as u8]).collect();
            encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
            Clip { kind: Kind::Image, size, text: String::new(), formats: vec![("png".into(), png)] }
        } else {
            Clip { kind: Kind::Text, size: (0, 0), text: text.clone(), formats: vec![("text".into(), text.into())] }
        };
        store.save(&clip, now - (count - i) * 1000, limits).unwrap();
    }
    let index = Index::from_bytes(store.list().unwrap());
    let pins: Vec<_> = index.matches().iter().skip(2).take(2).map(|&at| index.hash(at)).collect();
    store.change(&pins, Change::Pin).unwrap();
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn main() {
    eprintln!("Clept only runs on Windows, macOS and Linux.");
}
