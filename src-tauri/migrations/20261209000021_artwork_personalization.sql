-- OCR each design separately: never combine two recipients on a sheet into one identity.
CREATE TABLE artwork_text_variants (
    sha256 TEXT PRIMARY KEY,
    variants TEXT NOT NULL CHECK(json_valid(variants))
) STRICT;
