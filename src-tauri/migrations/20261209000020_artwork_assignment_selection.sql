-- Unknown historical ownership stays manual; never evict an explicit choice by inference.
ALTER TABLE artwork_confirmations ADD COLUMN assignment_source TEXT NOT NULL DEFAULT 'manual'
    CHECK(assignment_source IN ('manual','automatic'));
ALTER TABLE artwork_confirmations ADD COLUMN assignment_points INTEGER NOT NULL DEFAULT 0;
ALTER TABLE artwork_confirmations ADD COLUMN assignment_text INTEGER NOT NULL DEFAULT 0;
-- Recover historical automatic provenance only when its system audit matches this exact order
-- and is not older than the current confirmation. A later manual confirmation stays manual.
UPDATE artwork_confirmations AS a SET assignment_source='automatic'
WHERE EXISTS (
    SELECT 1 FROM audit_events e
    WHERE e.actor='system' AND e.action='automation.assigned' AND e.target=a.media_id
      AND e.occurred_at>=a.confirmed_at AND json_valid(e.detail)
      AND json_extract(e.detail,'$.sub_barcode')=a.sub_barcode
      AND json_extract(e.detail,'$.pw_order_id')=a.pw_order_id
);
