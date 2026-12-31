//! The type a file's bytes show, read as the WHATWG MIME Sniffing Standard reads one or more
//! narrowly, never more widely.

use crate::operation_log::__private::str_eq;

/// How many of a file's first bytes its type is read from: the longest MPEG frame, and the header
/// after it.
pub const SIGNATURE_LEN: usize = 1445;

/// A file starting as one of these is a page a browser runs scripts from.
const HTML: [&[u8]; 17] = [
    b"<!DOCTYPE HTML",
    b"<HTML",
    b"<HEAD",
    b"<SCRIPT",
    b"<IFRAME",
    b"<H1",
    b"<DIV",
    b"<FONT",
    b"<TABLE",
    b"<A",
    b"<STYLE",
    b"<TITLE",
    b"<B",
    b"<BODY",
    b"<BR",
    b"<P",
    b"<!--",
];

const PREFIXES: [(&[u8], &str); 11] = [
    (b"%PDF-", "application/pdf"),
    (b"%!PS-Adobe-", "application/postscript"),
    (b"\xFE\xFF", "text/plain"),
    (b"\xFF\xFE", "text/plain"),
    (b"\xEF\xBB\xBF", "text/plain"),
    (b"GIF87a", "image/gif"),
    (b"GIF89a", "image/gif"),
    (b"\x89PNG\r\n\x1A\n", "image/png"),
    (b"\xFF\xD8\xFF", "image/jpeg"),
    (b"fLaC", "audio/flac"),
    (b"\x1F\x8B\x08", "application/gzip"),
];

/// The type of the file starting with `head`, its first [`SIGNATURE_LEN`] bytes or all it holds;
/// `None` for an empty file, and for one no signature says.
pub(crate) fn content_type_of(head: &[u8]) -> Option<&'static str> {
    let written = head.trim_ascii_start();
    if HTML.iter().any(|opening| opens(written, opening)) {
        return Some("text/html");
    }
    if written.starts_with(b"<?xml") {
        return Some("application/xml");
    }
    if let Some((_, shown)) = PREFIXES.iter().find(|(prefix, _)| head.starts_with(prefix)) {
        return Some(shown);
    }
    match head {
        [] => None,
        [b'R', b'I', b'F', b'F', _, _, _, _, form @ ..] if form.starts_with(b"WEBPVP") => {
            Some("image/webp")
        }
        [b'R', b'I', b'F', b'F', _, _, _, _, form @ ..] if form.starts_with(b"WAVE") => {
            Some("audio/wav")
        }
        [b'I', b'D', b'3', 2..=4, ..] => Some("audio/mpeg"),
        [b'O', b'g', b'g', b'S', 0, ..] => Some("application/ogg"),
        [b'P', b'K', 3, 4, ..] => Some("application/zip"),
        _ if starts_two_mp3_frames(head) => Some("audio/mpeg"),
        _ if is_webm(head) => Some("video/webm"),
        _ => iso_media(head).or_else(|| (!head.iter().any(is_binary)).then_some("text/plain")),
    }
}

/// Whether `written` starts with `opening`, in any case, and ends that tag there.
fn opens(written: &[u8], opening: &[u8]) -> bool {
    written
        .split_at_checked(opening.len())
        .is_some_and(|(start, rest)| {
            start.eq_ignore_ascii_case(opening) && matches!(rest, [b' ' | b'>', ..])
        })
}

/// A byte no text holds.
fn is_binary(byte: &u8) -> bool {
    matches!(byte, 0..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F)
}

/// The type an ISO base media file's `ftyp` box names by its brands.
fn iso_media(head: &[u8]) -> Option<&'static str> {
    let (size, _) = head.split_first_chunk::<4>()?;
    let size = usize::try_from(u32::from_be_bytes(*size)).ok()?;
    let brands = head.get(4..size)?.strip_prefix(b"ftyp")?;
    let (major, rest) = brands.split_first_chunk::<4>()?;
    // The minor version stands before the compatible brands.
    let names = |brand: &[u8]| {
        let mut compatible = rest.as_chunks::<4>().0.iter().skip(1);
        compatible.any(|other| other.starts_with(brand))
    };
    match major {
        b"avif" | b"avis" => Some("image/avif"),
        b"heic" | b"heix" => Some("image/heic"),
        b"mif1" if names(b"avif") => Some("image/avif"),
        b"mif1" if names(b"heic") => Some("image/heic"),
        b"qt  " => Some("video/quicktime"),
        b"M4A " => Some("audio/mp4"),
        _ => (major.starts_with(b"mp4") || names(b"mp4")).then_some("video/mp4"),
    }
}

/// Whether an EBML header names the `webm` document type, among its first bytes.
fn is_webm(head: &[u8]) -> bool {
    let Some(header) = head.strip_prefix(b"\x1A\x45\xDF\xA3") else {
        return false;
    };
    (0..34).any(|at| match header.get(at..) {
        // The type's own length comes first, on as many bytes as its leading zeros say and one.
        Some([0x42, 0x82, len, rest @ ..]) => rest
            .get(len.leading_zeros() as usize..)
            .is_some_and(|named| named.starts_with(b"webm")),
        _ => false,
    })
}

/// Whether `head` is an MPEG Layer III frame and the start of the next, where the first ends.
fn starts_two_mp3_frames(head: &[u8]) -> bool {
    mp3_frame_len(head)
        .and_then(|len| mp3_frame_len(head.get(len..)?))
        .is_some()
}

/// The length ISO 11172-3 and 13818-3 give the Layer III frame `header` opens. The sniffing
/// standard's text swaps the two factors.
fn mp3_frame_len(header: &[u8]) -> Option<usize> {
    const MPEG_1: [usize; 14] = [
        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG_2: [usize; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let [0xFF, version, rates, _, ..] = *header else {
        return None;
    };
    let (factor, bitrates, frequencies) = match version & 0xFE {
        0xFA => (144_000, MPEG_1, [44_100, 48_000, 32_000]),
        0xF2 => (72_000, MPEG_2, [22_050, 24_000, 16_000]),
        0xE2 => (72_000, MPEG_2, [11_025, 12_000, 8_000]),
        _ => return None,
    };
    let bitrate = bitrates.get(usize::from(rates >> 4).checked_sub(1)?)?;
    let frequency = frequencies.get(usize::from(rates >> 2 & 3))?;
    Some(factor * bitrate / frequency + usize::from(rates >> 1 & 1))
}

macro_rules! acceptable {
    ($($media:literal),* $(,)?) => {
        /// The types an upload may accept: every one a file's bytes show, but those a browser or
        /// an interpreter runs scripts from.
        const ACCEPTABLE: &[&str] = &[$($media),*];

        /// Why any other is refused.
        const NOT_ACCEPTABLE: &str = concat!(
            "#[file] `accept` takes types a file's bytes show, and one of these is none of them: ",
            "text of any kind, CSV and JSON among them, shows as `text/plain`, and HTML, XML and ",
            "SVG, which carry scripts, are never taken. It takes:",
            $(" ", $media),*
        );
    };
}

acceptable![
    "application/gzip",
    "application/ogg",
    "application/pdf",
    "application/zip",
    "audio/flac",
    "audio/mp4",
    "audio/mpeg",
    "audio/wav",
    "image/avif",
    "image/gif",
    "image/heic",
    "image/jpeg",
    "image/png",
    "image/webp",
    "text/plain",
    "video/mp4",
    "video/quicktime",
    "video/webm",
];

/// Refuse the declaration, as it compiles, where `accept` names a type no file's bytes show.
#[track_caller]
pub(crate) const fn check_acceptable(accept: &[&str]) {
    let mut named = 0;
    while named < accept.len() {
        let mut row = 0;
        while !str_eq(accept[named], ACCEPTABLE[row]) {
            row += 1;
            assert!(row < ACCEPTABLE.len(), "{}", NOT_ACCEPTABLE);
        }
        named += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame at 128 kbit/s and 44.1 kHz, 417 bytes long, as an MP3 with no tag starts.
    fn mp3_frame() -> Vec<u8> {
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(b"\xFF\xFB\x90\x00");
        frame
    }

    fn ftyp(brands: &[u8]) -> Vec<u8> {
        let size = u32::try_from(8 + brands.len()).expect("a small box");
        [&size.to_be_bytes(), b"ftyp", brands].concat()
    }

    fn ebml(doc_type: &[u8]) -> Vec<u8> {
        [
            b"\x1A\x45\xDF\xA3\x01\0\0\0\0\0\0\x1F\x42\x86\x81\x01\x42\xF7\x81\x01\x42\x82",
            doc_type,
        ]
        .concat()
    }

    #[test]
    fn a_file_is_the_type_its_first_bytes_show() {
        let two_frames = [mp3_frame(), mp3_frame()].concat();
        let rows: [(&[u8], &str); 34] = [
            (b"%PDF-1.7", "application/pdf"),
            (b"\xFE\xFF\0h\0i", "text/plain"),
            (b"\xFF\xFEh\0i\0", "text/plain"),
            (b"\xEF\xBB\xBFhi", "text/plain"),
            (b"GIF87a", "image/gif"),
            (b"GIF89a", "image/gif"),
            (b"RIFF\x24\0\0\0WEBPVP8 ", "image/webp"),
            (b"\x89PNG\r\n\x1A\n\0", "image/png"),
            (b"\xFF\xD8\xFF\xE0", "image/jpeg"),
            (&ftyp(b"avif\0\0\0\0mif1"), "image/avif"),
            (&ftyp(b"avis\0\0\0\0"), "image/avif"),
            (&ftyp(b"mif1\0\0\0\0miafavif"), "image/avif"),
            (&ftyp(b"heic\0\0\0\0mif1"), "image/heic"),
            (&ftyp(b"heix\0\0\0\0"), "image/heic"),
            (&ftyp(b"mif1\0\0\0\0miafheic"), "image/heic"),
            (&ftyp(b"qt  \0\0\0\0"), "video/quicktime"),
            (&ftyp(b"M4A \0\0\0\0mp42"), "audio/mp4"),
            (&ftyp(b"mp42\0\0\0\0"), "video/mp4"),
            (&ftyp(b"isom\0\0\x02\0isomiso2avc1mp41"), "video/mp4"),
            (b"ID3\x04\0\0", "audio/mpeg"),
            (&two_frames, "audio/mpeg"),
            (b"OggS\0\x02", "application/ogg"),
            (b"RIFF\x24\0\0\0WAVEfmt ", "audio/wav"),
            (b"fLaC\0", "audio/flac"),
            (&ebml(b"\x84webm"), "video/webm"),
            (&ebml(b"\x40\x04webm"), "video/webm"),
            (b"\x1F\x8B\x08\0", "application/gzip"),
            (b"PK\x03\x04\x14", "application/zip"),
            (b"name,weight\nada,\x1B[1m60", "text/plain"),
            ("caf\u{e9}".as_bytes(), "text/plain"),
            // Near what another row reads.
            (b"BMI,weight", "text/plain"),
            (b"ID3,name", "text/plain"),
            (b"GIF88a", "text/plain"),
            (b"<html5>", "text/plain"),
        ];
        for (head, shown) in rows {
            assert_eq!(content_type_of(head), Some(shown), "{head:?}");
            check_acceptable(&[shown]);
        }
    }

    #[test]
    fn what_carries_scripts_shows_a_type_no_upload_accepts() {
        for (head, shown) in [
            (&b" \n\t<!doctype html>\n%PDF-1.7"[..], "text/html"),
            (b"<ScRiPt >alert(1)</script>", "text/html"),
            (b"<!-- %PDF- -->", "text/html"),
            (b"<?xml version=\"1.0\"?><svg/>", "application/xml"),
            (b"%!PS-Adobe-3.0", "application/postscript"),
        ] {
            assert_eq!(content_type_of(head), Some(shown), "{head:?}");
            assert!(!ACCEPTABLE.contains(&shown), "{shown}");
        }
    }

    #[test]
    fn a_file_no_signature_says_shows_no_type() {
        let mut one_frame = mp3_frame();
        one_frame.extend(b"\0\0\0\0");
        for head in [
            &b""[..],
            b"a\0b",
            &one_frame,
            b"RIFF\x24\0\0\0AVI LIST",
            b"\0\0\0\x20ftypmp42 cut",
            &ftyp(b"isom\0\0\x02\0isomiso2"),
            &ftyp(b"mif1\0\0\0\0miaf"),
            &ebml(b"\x88matroska"),
            b"ID3\x01\0",
            b"OggS\x01",
        ] {
            assert_eq!(content_type_of(head), None, "{head:?}");
        }
    }
}
