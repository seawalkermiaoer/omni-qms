-- Final plan section 3 item 4 and section 9 gate 1: one historical import with
-- an initial reconciliation, its snapshot boundary, and the checkpoint that
-- every later incremental run has to continue from.
--
-- The boundary a run was counted against is stored on the run itself, so a run
-- that has already been reconciled never changes when the checkpoint moves on.

ALTER TABLE source_sync_runs
    ADD COLUMN run_kind text NOT NULL DEFAULT 'INCREMENTAL'
        CHECK (run_kind IN ('INCREMENTAL', 'HISTORICAL_IMPORT')),
    ADD COLUMN snapshot_boundary timestamptz,
    ADD COLUMN covered_through timestamptz,
    ADD CONSTRAINT source_sync_runs_import_boundary CHECK (
        (run_kind = 'HISTORICAL_IMPORT') = (snapshot_boundary IS NOT NULL)
    );

-- The persisted checkpoint of one source system. It only ever moves forward and
-- only when a run is reconciled, so an unreconciled run can never be skipped.
CREATE TABLE IF NOT EXISTS source_sync_checkpoints (
    tenant_id       uuid        NOT NULL REFERENCES tenants (id),
    source_system   text        NOT NULL,
    covered_through timestamptz NOT NULL,
    last_run_pk     uuid        NOT NULL REFERENCES source_sync_runs (id),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, source_system)
);

ALTER TABLE source_sync_checkpoints ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_sync_checkpoints_tenant_isolation ON source_sync_checkpoints
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE ON source_sync_checkpoints TO qms_app;
