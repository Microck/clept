//! Small pictures for the list. The PNG is unpacked row by row and shrunk on the way, so a big
//! picture is never in memory whole.

/// Red, green, blue and alpha, not multiplied by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub size: (u32, u32),
    pub rgba: Vec<u8>,
}

/// A picture may unpack to this many pixels, more than an 8K screen three times over.
pub const PIXELS_MAX: u64 = 100_000_000;

/// The width and height of a PNG, or None when it is not one.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let head = bytes.get(..24)?;
    if !head.starts_with(b"\x89PNG\r\n\x1a\n") || &head[12..16] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes(head[at..at + 4].try_into().unwrap());
    let (width, height) = (number(16), number(20));
    (width > 0 && height > 0 && width as u64 * height as u64 <= PIXELS_MAX).then_some((width, height))
}

/// Unpacks a PNG to gray and alpha or to red, green, blue and alpha, 8 bits each.
pub fn decoder(png: &[u8]) -> Option<png::Reader<std::io::Cursor<&[u8]>>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    (info.width > 0 && info.height > 0 && info.width as u64 * info.height as u64 <= PIXELS_MAX).then_some(reader)
}

/// The picture made to fit, and never larger than it was. None for one that cannot be read, and for
/// an interlaced one, whose rows do not come in order.
pub fn preview(png: &[u8], fit: (u32, u32)) -> Option<Preview> {
    if fit.0 == 0 || fit.1 == 0 {
        return None;
    }
    let mut reader = decoder(png)?;
    let (width, height) = (reader.info().width as u64, reader.info().height as u64);
    if reader.info().interlaced {
        return None;
    }
    // Width and height over the same number, rounded, and at least a pixel.
    let (over, under) =
        if width * fit.1 as u64 > height * fit.0 as u64 { (fit.0 as u64, width) } else { (fit.1 as u64, height) };
    let small = |length: u64, limit: u32| {
        if over >= under { length } else { ((length * over + under / 2) / under).clamp(1, limit as u64) }
    };
    let (small_width, small_height) = (small(width, fit.0), small(height, fit.1));

    let gray = reader.output_color_type().0 == png::ColorType::GrayscaleAlpha;
    let mut rgba = Vec::with_capacity((small_width * small_height * 4) as usize);
    // For each pixel of the small row: the colours times their alpha, the alpha, and how many.
    let mut sums = vec![[0u64; 5]; small_width as usize];
    for y in 0..height {
        let row = reader.next_row().ok()??;
        let mut add = |x: usize, [red, green, blue, alpha]: [u8; 4]| {
            let sum = &mut sums[(x as u64 * small_width / width) as usize];
            for (total, colour) in sum.iter_mut().zip([red, green, blue]) {
                *total += colour as u64 * alpha as u64;
            }
            sum[3] += alpha as u64;
            sum[4] += 1;
        };
        if gray {
            row.data().as_chunks::<2>().0.iter().enumerate().for_each(|(x, &[gray, alpha])| add(x, [gray, gray, gray, alpha]));
        } else {
            row.data().as_chunks::<4>().0.iter().enumerate().for_each(|(x, &pixel)| add(x, pixel));
        }
        // The next row belongs to the next small one.
        if (y + 1) * small_height / height != y * small_height / height {
            for sum in &mut sums {
                let [colours @ .., alpha, count] = std::mem::take(sum);
                rgba.extend(colours.map(|colour| (colour / alpha.max(1)) as u8));
                rgba.push((alpha / count.max(1)) as u8);
            }
        }
    }
    Some(Preview { size: (small_width as u32, small_height as u32), rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(size: (u32, u32), color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
        encoder.set_color(color);
        encoder.write_header().unwrap().write_image_data(pixels).unwrap();
        out
    }

    #[test]
    fn pixels_are_averaged_and_clear_ones_add_no_colour() {
        // Left: red and nothing. Right: blue, twice.
        let pixels = [[255, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 0], [0, 0, 255, 255]].concat();
        let small = preview(&png((2, 2), png::ColorType::Rgba, &pixels), (2, 1)).unwrap();
        assert_eq!(small, Preview { size: (1, 1), rgba: vec![85, 0, 170, 191] });
        let same = preview(&png((2, 2), png::ColorType::Rgba, &pixels), (50, 50)).unwrap();
        // What colour a clear pixel would have had is of no use, so it is not kept.
        let shown = [[255, 0, 0, 255], [0, 0, 255, 255], [0; 4], [0, 0, 255, 255]].concat();
        assert_eq!(same, Preview { size: (2, 2), rgba: shown });
        let gray = preview(&png((2, 1), png::ColorType::Grayscale, &[10, 30]), (1, 1)).unwrap();
        assert_eq!(gray, Preview { size: (1, 1), rgba: vec![20, 20, 20, 255] });
    }

    #[test]
    fn every_shape_fits() {
        for (size, fits) in [((1000, 100), (160, 16)), ((30, 3000), (1, 56)), ((3, 2), (3, 2)), ((161, 57), (158, 56))] {
            let picture = png(size, png::ColorType::Grayscale, &vec![200; (size.0 * size.1) as usize]);
            let small = preview(&picture, (160, 56)).unwrap();
            assert_eq!(small.size, fits);
            assert_eq!(small.rgba.len(), (fits.0 * fits.1 * 4) as usize);
        }
        assert_eq!(preview(b"not a picture", (160, 56)), None);
        let one = png((2, 2), png::ColorType::Rgba, &[255; 16]);
        assert_eq!(preview(&one, (0, 0)), None);
        assert_eq!(preview(&one, (0, 56)), None);
        assert_eq!(preview(&one, (56, 0)), None);

        let mut zero_dim = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        zero_dim.extend_from_slice(&0u32.to_be_bytes());
        zero_dim.extend_from_slice(&0u32.to_be_bytes());
        assert_eq!(png_size(&zero_dim), None);

        let mut huge_dim = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        huge_dim.extend_from_slice(&u32::MAX.to_be_bytes());
        huge_dim.extend_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(png_size(&huge_dim), None);
    }
}
