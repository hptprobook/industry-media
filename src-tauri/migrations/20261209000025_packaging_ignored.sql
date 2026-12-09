-- Reversible local skip; keep original files, OCR evidence and upload receipts.
ALTER TABLE packaging_results ADD COLUMN ignored INTEGER NOT NULL DEFAULT 0 CHECK(ignored IN (0,1));
