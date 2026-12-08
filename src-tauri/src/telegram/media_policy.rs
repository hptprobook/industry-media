//! Which media is accepted, how it is named on disk and how its content is verified.
//! File names are built only from numeric ids and this allowlist: nothing remote reaches the path.

use std::path::PathBuf;

pub fn extension_for(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/tiff" => "tif",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        _ => return None,
    })
}

/// Bytes needed by [`signature_matches`].
pub const SIGNATURE_LEN: usize = 12;

/// Magic-byte check: the content must look like the declared MIME type.
pub fn signature_matches(mime: &str, head: &[u8]) -> bool {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    match mime {
        "image/jpeg" => at(0, &[0xFF, 0xD8, 0xFF]),
        "image/png" => at(0, b"\x89PNG\r\n\x1a\n"),
        "image/webp" => at(0, b"RIFF") && at(8, b"WEBP"),
        "image/tiff" => at(0, b"II*\0") || at(0, b"MM\0*"),
        "image/heic" | "image/heif" | "video/mp4" => at(4, b"ftyp"),
        "video/quicktime" => [b"ftyp", b"moov", b"mdat", b"wide", b"free"]
            .iter()
            .any(|atom| at(4, *atom)),
        "video/webm" | "video/x-matroska" => at(0, &[0x1A, 0x45, 0xDF, 0xA3]),
        _ => false,
    }
}

/// `<account>/<chat>/<message>.<ext>`, relative to the media directory.
pub fn relative_path(account_id: i64, chat_id: i64, message_id: i64, ext: &str) -> PathBuf {
    PathBuf::from(account_id.to_string())
        .join(chat_id.to_string())
        .join(format!("{message_id}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_and_signatures() {
        assert_eq!(extension_for("image/jpeg"), Some("jpg"));
        for mime in ["application/zip", "image/svg+xml", "text/html", "../x"] {
            assert_eq!(extension_for(mime), None, "{mime}");
        }
        assert!(signature_matches("image/jpeg", &[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(signature_matches("video/mp4", b"\0\0\0\x18ftypmp42"));
        assert!(signature_matches("image/webp", b"RIFF\0\0\0\0WEBP"));
        assert!(!signature_matches("image/png", b"MZ\x90\0 not a png"));
        assert!(!signature_matches("image/jpeg", b""));
    }

    #[test]
    fn path_is_built_from_ids_only() {
        let p = relative_path(7, -1_000_000_000_005, 42, "jpg");
        assert_eq!(p, PathBuf::from("7/-1000000000005/42.jpg"));
        assert!(p.is_relative());
    }
}
