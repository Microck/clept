//! Strict parsing of standalone CSS-style hex color strings.

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(hi: u8, lo: u8) -> Option<u8> {
    Some((hex_nibble(hi)? << 4) | hex_nibble(lo)?)
}

/// Parses a standalone hex color string into `[r, g, b, a]` sRGB bytes.
///
/// Trims leading and trailing ASCII whitespace, requires a leading `#`, and accepts
/// only 3 (`#RGB`), 4 (`#RGBA`), 6 (`#RRGGBB`), or 8 (`#RRGGBBAA`) ASCII hex digits.
pub fn parse_hex_color(text: &str) -> Option<[u8; 4]> {
    let [r1, r2, g1, g2, b1, b2, a1, a2] = match *text.trim_ascii().strip_prefix('#')?.as_bytes() {
        [r, g, b] => [r, r, g, g, b, b, b'f', b'f'],
        [r, g, b, a] => [r, r, g, g, b, b, a, a],
        [r1, r2, g1, g2, b1, b2] => [r1, r2, g1, g2, b1, b2, b'f', b'f'],
        [r1, r2, g1, g2, b1, b2, a1, a2] => [r1, r2, g1, g2, b1, b2, a1, a2],
        _ => return None,
    };
    Some([hex_byte(r1, r2)?, hex_byte(g1, g2)?, hex_byte(b1, b2)?, hex_byte(a1, a2)?])
}

/// Composites an sRGB `[r, g, b, a]` color over an opaque sRGB `[r, g, b]` background
/// using standard sRGB source-over blending (matching CSS and CoreGraphics).
pub fn composite_over_srgb([r, g, b, a]: [u8; 4], bg: [u8; 3]) -> [u8; 3] {
    let alpha = u16::from(a);
    let inv = 255 - alpha;
    let blend = |fg: u8, bg: u8| ((u16::from(fg) * alpha + u16::from(bg) * inv + 127) / 255) as u8;
    [blend(r, bg[0]), blend(g, bg[1]), blend(b, bg[2])]
}

#[cfg(test)]
mod tests {
    use super::{composite_over_srgb, parse_hex_color};

    #[test]
    fn parses_shorthand_rgb_and_rgba() {
        assert_eq!(parse_hex_color("#000"), Some([0x00, 0x00, 0x00, 0xff]));
        assert_eq!(parse_hex_color("#fff"), Some([0xff, 0xff, 0xff, 0xff]));
        assert_eq!(parse_hex_color("#abc"), Some([0xaa, 0xbb, 0xcc, 0xff]));
        assert_eq!(parse_hex_color("#f09"), Some([0xff, 0x00, 0x99, 0xff]));
        assert_eq!(parse_hex_color("#0000"), Some([0x00, 0x00, 0x00, 0x00]));
        assert_eq!(parse_hex_color("#ffff"), Some([0xff, 0xff, 0xff, 0xff]));
        assert_eq!(parse_hex_color("#abcd"), Some([0xaa, 0xbb, 0xcc, 0xdd]));
        assert_eq!(parse_hex_color("#1238"), Some([0x11, 0x22, 0x33, 0x88]));
    }

    #[test]
    fn parses_full_rrggbb_and_rrggbbaa() {
        assert_eq!(parse_hex_color("#000000"), Some([0x00, 0x00, 0x00, 0xff]));
        assert_eq!(parse_hex_color("#ffffff"), Some([0xff, 0xff, 0xff, 0xff]));
        assert_eq!(parse_hex_color("#02787d"), Some([0x02, 0x78, 0x7d, 0xff]));
        assert_eq!(parse_hex_color("#171719"), Some([0x17, 0x17, 0x19, 0xff]));
        assert_eq!(parse_hex_color("#00000000"), Some([0x00, 0x00, 0x00, 0x00]));
        assert_eq!(parse_hex_color("#ffffffff"), Some([0xff, 0xff, 0xff, 0xff]));
        assert_eq!(parse_hex_color("#02787d80"), Some([0x02, 0x78, 0x7d, 0x80]));
        assert_eq!(parse_hex_color("#12345678"), Some([0x12, 0x34, 0x56, 0x78]));
    }

    #[test]
    fn accepts_upper_lower_and_mixed_case() {
        assert_eq!(parse_hex_color("#ABC"), Some([0xaa, 0xbb, 0xcc, 0xff]));
        assert_eq!(parse_hex_color("#aBc"), Some([0xaa, 0xbb, 0xcc, 0xff]));
        assert_eq!(parse_hex_color("#AbCd"), Some([0xaa, 0xbb, 0xcc, 0xdd]));
        assert_eq!(parse_hex_color("#DEADBEEF"), Some([0xde, 0xad, 0xbe, 0xef]));
        assert_eq!(parse_hex_color("#aBcDeF"), Some([0xab, 0xcd, 0xef, 0xff]));
        assert_eq!(parse_hex_color("#0aB1cD2e"), Some([0x0a, 0xb1, 0xcd, 0x2e]));
    }

    #[test]
    fn trims_only_surrounding_ascii_whitespace() {
        assert_eq!(parse_hex_color("  #02787d  "), Some([0x02, 0x78, 0x7d, 0xff]));
        assert_eq!(parse_hex_color("\t\r\n#abc\n\x0c "), Some([0xaa, 0xbb, 0xcc, 0xff]));
        assert_eq!(parse_hex_color(" #1234\r\n"), Some([0x11, 0x22, 0x33, 0x44]));
        // Non-ASCII whitespace (NBSP) is intentionally rejected.
        assert_eq!(parse_hex_color("\u{00a0}#ffffff"), None);
        assert_eq!(parse_hex_color("#ffffff\u{00a0}"), None);
        // Internal whitespace is rejected.
        assert_eq!(parse_hex_color("# fff"), None);
        assert_eq!(parse_hex_color("#f f f"), None);
        assert_eq!(parse_hex_color("#ff ff ff"), None);
    }

    #[test]
    fn rejects_invalid_lengths() {
        for sample in [
            "",
            "   ",
            "#",
            "#1",
            "#12",
            "#12345",
            "#1234567",
            "#123456789",
            "#0123456789abcdef",
            "#a1b2c3d",
        ] {
            assert_eq!(parse_hex_color(sample), None, "expected None for {sample:?}");
        }
    }

    #[test]
    fn rejects_missing_hash_non_hex_and_prose() {
        for sample in [
            "fff",
            "ffffff",
            "02787d",
            "0x02787d",
            "##fff",
            "##ffffff",
            "#ggg",
            "#12345g",
            "#1234567z",
            "#include",
            "#define",
            "#ff_ff_ff",
            "#+ff",
            "#-ff",
            "#fff;",
            "#ffffff,",
            "#ffffff trailing",
            "color: #ffffff",
            "background: #02787d;",
            "#\u{ff46}\u{ff46}\u{ff46}",
            "#ff\0",
            "a1b2c3d",
            "9c3b8ef",
        ] {
            assert_eq!(parse_hex_color(sample), None, "expected None for {sample:?}");
        }
    }

    #[test]
    fn composites_translucent_colors_in_srgb() {
        let white = [0xff, 0xff, 0xff];
        let dark = [0x17, 0x17, 0x19];

        assert_eq!(composite_over_srgb([0x02, 0x78, 0x7d, 0xff], white), [0x02, 0x78, 0x7d]);
        assert_eq!(composite_over_srgb([0x02, 0x78, 0x7d, 0xff], dark), [0x02, 0x78, 0x7d]);
        assert_eq!(composite_over_srgb([0xff, 0x00, 0x00, 0x00], white), white);
        assert_eq!(composite_over_srgb([0xff, 0x00, 0x00, 0x00], dark), dark);
        assert_eq!(composite_over_srgb([0x00, 0x00, 0x00, 0x80], white), [127, 127, 127]);
        assert_eq!(composite_over_srgb([0x00, 0xff, 0x00, 0x80], white), [127, 255, 127]);
        assert_eq!(composite_over_srgb([0x00, 0xff, 0x00, 0x80], dark), [11, 139, 12]);
        for a in 0..=255u8 {
            assert_eq!(composite_over_srgb([dark[0], dark[1], dark[2], a], dark), dark);
        }
    }
}
