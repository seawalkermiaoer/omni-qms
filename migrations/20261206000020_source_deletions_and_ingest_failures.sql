-- Final plan section 3 item 6: deletion markers and the inbound dead letter.
--
-- A source system may delete a fact; the platform records that as a marker
-- version instead of erasing history, so every earlier version and every signed
-- snapshot stays readable. An ingest that keeps failing is dead-lettered after a
-- bounded number of attempts instead of being retried forever, and only a human
-- may replay it.

ALTER TABLE source_record_versions
    ADD COLUMN IF NOT EXISTS deletion_marker boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS deletion_reason text;

ALTER TABLE source_records
    ADD COLUMN IF NOT EXISTS deleted_at timestamptz;

CREATE TABLE IF NOT EXISTS source_ingest_failures (
    id                        uuid        PRIMARY KEY,
    tenant_id                 uuid        NOT NULL REFERENCES tenants (id),
    source_system             text        NOT NULL CHECK (length(btrim(source_system)) > 0),
    source_record_id          text        NOT NULL CHECK (length(btrim(source_record_id)) > 0),
    sync_run_id               text        NOT NULL,
    attempt_count             integer     NOT NULL DEFAULT 1 CHECK (attempt_count > 0),
    status                    text        NOT NULL DEFAULT 'OPEN'
                              CHECK (status IN ('OPEN', 'DEAD_LETTER', 'REPLAYED')),
    last_error_code           text        NOT NULL,
    last_error_message        text        NOT NULL,
    request_payload           jsonb       NOT NULL,
    first_failed_at           timestamptz NOT NULL DEFAULT now(),
    last_failed_at            timestamptz NOT NULL DEFAULT now(),
    replayed_at               timestamptz,
    replayed_by_actor_id      uuid,
    replayed_source_record_id uuid,
    UNIQUE (tenant_id, source_system, source_record_id)
);

ALTER TABLE source_ingest_failures ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_ingest_failures_tenant_isolation ON source_ingest_failures
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE ON source_ingest_failures TO qms_app;
