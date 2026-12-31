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
    read_png(png, png::Transformations::normalize_to_color8() | png::Transformations::ALPHA)
}

fn read_png(png: &[u8], transform: png::Transformations) -> Option<png::Reader<std::io::Cursor<&[u8]>>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    // The original PNG keeps its metadata. Reading dimensions or pixels needn't unpack it.
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(transform);
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    (info.width > 0 && info.height > 0 && info.width as u64 * info.height as u64 <= PIXELS_MAX).then_some(reader)
}

/// The picture made to fit, and never larger than it was. None for one that cannot be read, and for
/// an interlaced one, whose rows do not come in order. Stop if the row leaves the list.
pub fn preview(png: &[u8], fit: (u32, u32), mut cancelled: impl FnMut() -> bool) -> Option<Preview> {
    if fit.0 == 0 || fit.1 == 0 {
        return None;
    }
    // Expand palettes and transparency, but avoid writing a full row of
    // redundant alpha bytes for an opaque screenshot.
    let mut reader = read_png(png, png::Transformations::normalize_to_color8())?;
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

    let color = reader.output_color_type().0;
    let has_alpha = matches!(color, png::ColorType::GrayscaleAlpha | png::ColorType::Rgba);
    let mut rgba = Vec::with_capacity((small_width * small_height * 4) as usize);
    // Each column ends at the first pixel that belongs to the next one.
    // These boundaries are the same for every row, even when the ratio is fractional.
    let mut columns: Vec<_> = (1..=small_width)
        .map(|column| ((column * width).div_ceil(small_width) as usize, [0u64; 4]))
        .collect();
    let mut y = 0;
    for line in 1..=small_height {
        if cancelled() { return None }
        let bottom = (line * height).div_ceil(small_height);
        for _ in y..bottom {
            let row = reader.next_row().ok()??;
            let pixels = row.data();
            // Opaque pixels have equal weight. Using 1 avoids multiplying every channel by 255.
            match color {
                png::ColorType::Grayscale => add_row(&mut columns, pixels.as_chunks::<1>().0, |[g]| [g, g, g, 1]),
                png::ColorType::GrayscaleAlpha => add_row(&mut columns, pixels.as_chunks::<2>().0, |[g, a]| [g, g, g, a]),
                png::ColorType::Rgb => add_row(&mut columns, pixels.as_chunks::<3>().0, |[r, g, b]| [r, g, b, 1]),
                png::ColorType::Rgba => add_row(&mut columns, pixels.as_chunks::<4>().0, |rgba| rgba),
                png::ColorType::Indexed => unreachable!("normalize_to_color8 expands palettes"),
            }
        }
        let mut left = 0;
        for (right, sum) in &mut columns {
            let count = (*right - left) as u64 * (bottom - y);
            let [colours @ .., alpha] = std::mem::take(sum);
            rgba.extend(colours.map(|colour| (colour / alpha.max(1)) as u8));
            rgba.push(if has_alpha { (alpha / count) as u8 } else { 255 });
            left = *right;
        }
        y = bottom;
    }
    Some(Preview { size: (small_width as u32, small_height as u32), rgba })
}

fn add_row<const N: usize>(columns: &mut [(usize, [u64; 4])], row: &[[u8; N]], rgba: impl Fn([u8; N]) -> [u8; 4]) {
    let mut left = 0;
    for (right, sum) in columns {
        let [mut red, mut green, mut blue, mut alpha] = *sum;
        for &pixel in &row[left..*right] {
            let [r, g, b, a] = rgba(pixel);
            red += r as u64 * a as u64;
            green += g as u64 * a as u64;
            blue += b as u64 * a as u64;
            alpha += a as u64;
        }
        *sum = [red, green, blue, alpha];
        left = *right;
    }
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
    fn a_cancelled_thumbnail_stops_between_rows_and_can_be_requested_again() {
        let image = png((64, 64), png::ColorType::Rgb, &[90, 60, 30].repeat(64 * 64));
        let mut rows = 0;
        let cancelled = preview(&image, (8, 8), || {
            rows += 1;
            rows == 2
        });
        assert_eq!(rows, 2);
        assert_eq!(cancelled, None);
        let again = preview(&image, (8, 8), || false).unwrap();
        assert_eq!(again.rgba, [90, 60, 30, 255].repeat(8 * 8));
    }

    #[test]
    fn pixels_are_averaged_and_clear_ones_add_no_colour() {
        // Left: red and nothing. Right: blue, twice.
        let pixels = [[255, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 0], [0, 0, 255, 255]].concat();
        let small = preview(&png((2, 2), png::ColorType::Rgba, &pixels), (2, 1), || false).unwrap();
        assert_eq!(small, Preview { size: (1, 1), rgba: vec![85, 0, 170, 191] });
        let same = preview(&png((2, 2), png::ColorType::Rgba, &pixels), (50, 50), || false).unwrap();
        // What colour a clear pixel would have had is of no use, so it is not kept.
        let shown = [[255, 0, 0, 255], [0, 0, 255, 255], [0; 4], [0, 0, 255, 255]].concat();
        assert_eq!(same, Preview { size: (2, 2), rgba: shown });
        let gray = preview(&png((2, 1), png::ColorType::Grayscale, &[10, 30]), (1, 1), || false).unwrap();
        assert_eq!(gray, Preview { size: (1, 1), rgba: vec![20, 20, 20, 255] });
    }

    #[test]
    fn opaque_and_paletted_images_keep_their_colours_and_transparency() {
        let colours = [180, 90, 60, 20, 10, 0];
        let rgb = png((2, 1), png::ColorType::Rgb, &colours);
        assert_eq!(preview(&rgb, (1, 1), || false).unwrap().rgba, [100, 50, 30, 255]);
        assert_eq!(decoder(&rgb).unwrap().output_color_type().0, png::ColorType::Rgba);
        let gray = png((2, 1), png::ColorType::GrayscaleAlpha, &[20, 0, 60, 128]);
        assert_eq!(preview(&gray, (1, 1), || false).unwrap().rgba, [60, 60, 60, 64]);

        for transparent in [false, true] {
            let mut indexed = Vec::new();
            let mut encoder = png::Encoder::new(&mut indexed, 2, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_palette(colours.as_slice());
            if transparent {
                encoder.set_trns([0, 255].as_slice());
            }
            encoder.write_header().unwrap().write_image_data(&[0, 1]).unwrap();
            let expected = if transparent { [20, 10, 0, 127] } else { [100, 50, 30, 255] };
            assert_eq!(preview(&indexed, (1, 1), || false).unwrap().rgba, expected);
        }
    }

    #[test]
    fn uneven_columns_keep_their_pixels_and_alpha() {
        let (width, height) = (37, 19);
        let pixels: Vec<_> = (0..width * height)
            .flat_map(|i| [i as u8, (i * 3) as u8, (i / 5) as u8, (i * 19) as u8])
            .collect();
        let image = png((width, height), png::ColorType::Rgba, &pixels);
        for fit in [(13, 9), (31, 7), (1, 1), (37, 19)] {
            let shown = preview(&image, fit, || false).unwrap();
            let (w, h) = shown.size;
            let mut cells = vec![[0u64; 5]; (w * h) as usize];
            for (at, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (at as u32 % width, at as u32 / width);
                let cell = &mut cells[((y * h / height) * w + x * w / width) as usize];
                for c in 0..3 {
                    cell[c] += u64::from(p[c]) * u64::from(p[3]);
                }
                cell[3] += u64::from(p[3]);
                cell[4] += 1;
            }
            for (&pixel, [r, g, b, alpha, count]) in shown.rgba.as_chunks::<4>().0.iter().zip(cells) {
                let colour = |sum| (sum / alpha.max(1)) as u8;
                assert_eq!(pixel, [colour(r), colour(g), colour(b), (alpha / count) as u8]);
            }
        }
    }

    #[test]
    fn every_shape_fits() {
        for (size, fits) in [((1000, 100), (160, 16)), ((30, 3000), (1, 56)), ((3, 2), (3, 2)), ((161, 57), (158, 56))] {
            let picture = png(size, png::ColorType::Grayscale, &vec![200; (size.0 * size.1) as usize]);
            let small = preview(&picture, (160, 56), || false).unwrap();
            assert_eq!(small.size, fits);
            assert_eq!(small.rgba.len(), (fits.0 * fits.1 * 4) as usize);
        }
        assert_eq!(preview(b"not a picture", (160, 56), || false), None);
        let one = png((2, 2), png::ColorType::Rgba, &[255; 16]);
        assert_eq!(preview(&one, (0, 0), || false), None);
        assert_eq!(preview(&one, (0, 56), || false), None);
        assert_eq!(preview(&one, (56, 0), || false), None);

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
