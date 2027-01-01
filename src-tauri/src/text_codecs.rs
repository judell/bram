//! Percent escapes, base64, text-file encodings and UTC timestamps.

use base64::{
    alphabet,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
    Engine as _,
};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use time::Date;

// RFC 3986's unreserved characters stay as they are.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

// Callers cut markers mid-field, so stray low bits are not an error.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::RequireNone)
        .with_decode_allow_trailing_bits(true),
);

pub(crate) fn percent_encode(s: &str) -> String {
    utf8_percent_encode(s, ESCAPED).to_string()
}

pub(crate) fn percent_decode(s: &str) -> String {
    // `+` is a space (form encoding). Replaced first, so `%2B` stays a `+`.
    percent_decode_str(&s.replace('+', " "))
        .decode_utf8_lossy()
        .into_owned()
}

pub(crate) fn st_decode_base64(input: &str) -> Option<Vec<u8>> {
    // The library takes neither line breaks nor misplaced padding.
    let mut symbols: Vec<u8> = input
        .bytes()
        .filter(|b| *b != b'=' && !b.is_ascii_whitespace())
        .collect();
    // It also rejects a lone final symbol, which a cut-off field can end in.
    // Complete the pair, then drop the byte that makes.
    let cut = symbols.len() % 4 == 1;
    if cut {
        symbols.push(b'A');
    }
    let mut out = BASE64.decode(symbols).ok()?;
    if cut {
        out.pop();
    }
    Some(out)
}

// A file another program wrote, as text: UTF-16 by its byte-order mark (what
// `>` writes in Windows PowerShell 5.1), otherwise UTF-8, with a mark or not.
// None when the bytes are neither.
pub(crate) fn decode_text_file(bytes: &[u8]) -> Option<String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.chunks_exact(2);
        if !units.remainder().is_empty() {
            return None;
        }
        let units: Vec<u16> = units.map(|u| unit([u[0], u[1]])).collect();
        String::from_utf16(&units).ok()
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] | rest => String::from_utf8(rest.to_vec()).ok(),
    }
}

pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    // `time` stops at year 9999. The calendar repeats every 400 years
    // (146,097 days), so look up the date in the cycle starting 1970.
    // 2,440,588 is 1970-01-01. The whole cycle is in range.
    let julian = 2_440_588 + z.rem_euclid(146_097) as i32;
    let (year, month, day) = Date::from_julian_day(julian)
        .unwrap_or(Date::MIN)
        .to_calendar_date();
    let year = i64::from(year) + 400 * z.div_euclid(146_097);
    (year, u8::from(month).into(), day.into())
}

pub(crate) fn format_iso_utc(ms: i64) -> String {
    let secs = ms / 1000;
    let (y, mo, d) = civil_from_days(secs.div_euclid(86400));
    let secs_of_day = secs.rem_euclid(86400);
    let h = secs_of_day / 3600;
    let m = secs_of_day % 3600 / 60;
    let s = secs_of_day % 60;
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, mo, d, h, m, s)
}

// Millisecond-precision variant for bram-trace lines, where sub-second
// alignment with inspector trace `ts` fields matters.
pub(crate) fn format_iso_utc_ms(ms: i64) -> String {
    let whole = format_iso_utc(ms);
    format!(
        "{}.{:03}Z",
        whole.trim_end_matches('Z'),
        ms.rem_euclid(1000)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_escapes() {
        assert_eq!(percent_encode("a b+~/é"), "a%20b%2B~%2F%C3%A9");
        assert_eq!(percent_decode("a+b%2Bc%c3%A9"), "a b+cé");
        assert_eq!(percent_decode("%zz%4%+1%%41%"), "%zz%4% 1%A%");
        assert_eq!(percent_decode("%FF"), "\u{FFFD}");
    }

    #[test]
    fn base64_is_lenient_about_padding_breaks_and_cuts() {
        // The last one has stray low bits.
        for input in ["aGVsbG8=", "aGVsbG8", "aGVs\r\nbG8 =", "aGVsbG9"] {
            assert_eq!(st_decode_base64(input).as_deref(), Some(&b"hello"[..]));
        }
        assert_eq!(st_decode_base64("aGVsb").as_deref(), Some(&b"hel"[..]));
        assert_eq!(st_decode_base64("aGVs-"), None);
        assert_eq!(st_decode_base64("aGV_"), None);
    }

    #[test]
    fn text_files_decode_by_their_mark() {
        let text = "{\"nonce\":\"é😀\"}\r\n";
        let utf16 = |mark: [u8; 2], unit: fn(u16) -> [u8; 2]| {
            let mut out = mark.to_vec();
            out.extend(text.encode_utf16().flat_map(unit));
            out
        };
        for bytes in [
            text.as_bytes().to_vec(),
            [&b"\xef\xbb\xbf"[..], text.as_bytes()].concat(),
            utf16([0xff, 0xfe], u16::to_le_bytes),
            utf16([0xfe, 0xff], u16::to_be_bytes),
        ] {
            assert_eq!(decode_text_file(&bytes).as_deref(), Some(text));
        }
        // What Windows PowerShell 5.1 wrote for `echo '{}' > file`.
        assert_eq!(
            decode_text_file(b"\xff\xfe{\0}\0\r\0\n\0").as_deref(),
            Some("{}\r\n")
        );
        // Created, not written yet: with and without the mark.
        assert_eq!(decode_text_file(b"").as_deref(), Some(""));
        assert_eq!(decode_text_file(b"\xff\xfe").as_deref(), Some(""));
        // Cut mid-unit, a lone surrogate, and no text at all.
        for bytes in [&b"\xff\xfe{"[..], b"\xff\xfe\x00\xd8", b"{\xff}"] {
            assert_eq!(decode_text_file(bytes), None);
        }
    }

    #[test]
    fn timestamps() {
        assert_eq!(format_iso_utc_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_iso_utc_ms(-86_400_000), "1969-12-31T00:00:00.000Z");
        assert_eq!(format_iso_utc(951_827_696_789), "2000-02-29T12:34:56Z");
        assert_eq!(format_iso_utc(253_402_300_800_000), "10000-01-01T00:00:00Z");
        // Extremes must not panic.
        format_iso_utc_ms(i64::MIN);
        format_iso_utc_ms(i64::MAX);
        civil_from_days(i64::MIN);
        civil_from_days(i64::MAX);
    }
}
