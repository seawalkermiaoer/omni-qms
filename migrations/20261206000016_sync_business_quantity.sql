-- Final plan section 3 item 7, section 9 gate 1: reconciliation has to check the
-- business quantity as well as the record count, and every difference in both
-- dimensions needs its own named explanation.
--
-- A fact that carries no quantity cannot prove a declared quantity, so the
-- column stays nullable and the reconciliation reports the run as unverifiable
-- instead of inventing a number.

ALTER TABLE source_record_versions
    ADD COLUMN quantity bigint CHECK (quantity >= 0);

ALTER TABLE source_sync_runs
    ADD COLUMN declared_quantity bigint NOT NULL CHECK (declared_quantity >= 0);

ALTER TABLE source_sync_explanations
    ADD COLUMN dimension text NOT NULL CHECK (dimension IN ('RECORD_COUNT', 'QUANTITY'));
