//! `BarcodeParser`: what a decoded value looks like. It never claims an order exists.
//!
//! Order codes have no fixed format (some come from marketplaces or are typed by hand), so anything
//! not recognised stays `Unknown` and has to be looked up in Industry.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Industry sub-order-item barcode: 14 digits, `420…` (production) or `10…` (replacement).
    SubBarcode,
    /// `pwOrderId` with the `PW` prefix, as printed on Industry labels.
    OrderCode,
    /// Carrier shipping label: not an order identifier.
    Tracking,
    /// Retail EAN code: not an order identifier.
    ProductCode,
    Unknown,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SubBarcode => "sub_barcode",
            Self::OrderCode => "order_code",
            Self::Tracking => "tracking",
            Self::ProductCode => "product_code",
            Self::Unknown => "unknown",
        }
    }
}

pub fn parse(raw: &str, format: &str) -> Kind {
    // GS1-128 labels carry FNC1/group separators around the digits.
    let value = raw.trim_matches(|c: char| c.is_whitespace() || c.is_control());
    let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
    if format.starts_with("EAN") {
        return Kind::ProductCode;
    }
    if digits && value.len() == 14 && (value.starts_with("420") || value.starts_with("10")) {
        return Kind::SubBarcode;
    }
    // USPS (420 + ZIP + tracking, or 9x…) and UPS.
    if (digits
        && (20..=34).contains(&value.len())
        && (value.starts_with("420") || value.starts_with('9')))
        || (value.len() == 18 && value.starts_with("1Z"))
    {
        return Kind::Tracking;
    }
    if is_order_code(value) {
        return Kind::OrderCode;
    }
    Kind::Unknown
}

/// `PW-123`, `PWT123`: `PW`, up to three letters, optional dash, digits.
fn is_order_code(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("PW") else {
        return false;
    };
    let letters = rest.bytes().take_while(u8::is_ascii_uppercase).count();
    let rest = &rest[letters..];
    let number = rest.strip_prefix('-').unwrap_or(rest);
    letters <= 3 && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_known_shapes() {
        for (value, format, kind) in [
            ("42000000000123", "CODE_128", Kind::SubBarcode),
            ("10000000000007", "CODE_128", Kind::SubBarcode),
            ("PW-1001", "CODE_128", Kind::OrderCode),
            ("PWT98765", "QR_CODE", Kind::OrderCode),
            ("420900019400111899223197428490", "CODE_128", Kind::Tracking),
            ("1Z999AA10123456784", "CODE_128", Kind::Tracking),
            ("4006381333931", "EAN_13", Kind::ProductCode),
            ("4200000000012", "CODE_128", Kind::Unknown),
            // Production label: a bare pwOrderId. Its shape proves nothing; Industry must confirm it.
            ("4138553630", "CODE_128", Kind::Unknown),
            ("111-2223333-4445555", "CODE_128", Kind::Unknown),
            ("PW-", "CODE_39", Kind::Unknown),
            ("https://example.com/PW-1", "QR_CODE", Kind::Unknown),
            ("", "CODE_128", Kind::Unknown),
        ] {
            assert_eq!(parse(value, format), kind, "{value}");
        }
    }
}
