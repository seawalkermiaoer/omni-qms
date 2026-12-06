-- Final plan section 2: a source system that reports no version.
--
-- The platform never fabricates a version or a collection time. A tenant that
-- ingests from a versionless system declares `version_scheme` PAYLOAD_DIGEST in
-- the source data contract, and every version row then carries the digest of the
-- delivered payload as its change key next to an empty source version.

ALTER TABLE source_record_versions
    ALTER COLUMN source_version DROP NOT NULL;

ALTER TABLE source_record_versions
    ADD COLUMN IF NOT EXISTS change_scheme text NOT NULL DEFAULT 'SOURCE_VERSION'
        CHECK (change_scheme IN ('SOURCE_VERSION', 'PAYLOAD_DIGEST')),
    ADD COLUMN IF NOT EXISTS change_key text NOT NULL DEFAULT '';

UPDATE source_record_versions
   SET change_key = source_version
 WHERE change_key = '' AND source_version IS NOT NULL;

ALTER TABLE source_record_versions
    ADD CONSTRAINT source_record_versions_change_key_present
        CHECK (length(btrim(change_key)) > 0);

ALTER TABLE source_record_versions
    ADD CONSTRAINT source_record_versions_change_scheme_matches_version
        CHECK ((change_scheme = 'SOURCE_VERSION') = (source_version IS NOT NULL));

ALTER TABLE source_data_contracts
    ADD COLUMN IF NOT EXISTS version_scheme text NOT NULL DEFAULT 'SOURCE_VERSION'
        CHECK (version_scheme IN ('SOURCE_VERSION', 'PAYLOAD_DIGEST'));
