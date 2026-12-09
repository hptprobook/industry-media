-- Barcode recognition was removed from the app, with everything it stored.
DELETE FROM jobs WHERE category = 'recognition';
DELETE FROM job_pauses WHERE category = 'recognition';
DROP TABLE recognition_barcodes;
DROP TABLE recognition_scans;
