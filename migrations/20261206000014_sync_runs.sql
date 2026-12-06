-- Final plan section 3 items 7 and 8, section 9 gate 1: sync run declarations,
-- reconciliation against what was actually ingested, and evidence freshness.
--
-- "The interface returned 200" is not completeness. A source system declares
-- what a run was supposed to deliver; the platform counts what it ingested and
-- every difference has to be explained item by item by a named owner. Rows are
-- append-only: a declaration and an explanation are never edited.

CREATE TABLE IF NOT EXISTS source_sync_runs (
    id                    uuid PRIMARY KEY,
    tenant_id             uuid        NOT NULL REFERENCES tenants (id),
    source_system         text        NOT NULL,
    sync_run_id           text        NOT NULL,
    declared_record_count bigint      NOT NULL CHECK (declared_record_count >= 0),
    unit                  text        NOT NULL CHECK (length(btrim(unit)) > 0),
    window_start          timestamptz NOT NULL,
    window_end            timestamptz NOT NULL,
    declared_by_actor_id  uuid        NOT NULL,
    declared_at           timestamptz NOT NULL DEFAULT now(),
    CHECK (window_end >= window_start),
    UNIQUE (tenant_id, source_system, sync_run_id)
);

CREATE INDEX IF NOT EXISTS source_sync_runs_system_idx
    ON source_sync_runs (tenant_id, source_system, declared_at DESC);

CREATE TRIGGER trg_source_sync_runs_append_only
    BEFORE UPDATE OR DELETE ON source_sync_runs
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

ALTER TABLE source_sync_runs ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_sync_runs_tenant_isolation ON source_sync_runs
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT ON source_sync_runs TO qms_app;

CREATE TABLE IF NOT EXISTS source_sync_explanations (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    sync_run_pk          uuid        NOT NULL REFERENCES source_sync_runs (id),
    difference           bigint      NOT NULL CHECK (difference <> 0),
    reason               text        NOT NULL CHECK (length(btrim(reason)) > 0),
    named_owner          text        NOT NULL CHECK (length(btrim(named_owner)) > 0),
    recorded_by_actor_id uuid        NOT NULL,
    recorded_at          timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS source_sync_explanations_run_idx
    ON source_sync_explanations (tenant_id, sync_run_pk, recorded_at ASC);

CREATE TRIGGER trg_source_sync_explanations_append_only
    BEFORE UPDATE OR DELETE ON source_sync_explanations
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

ALTER TABLE source_sync_explanations ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_sync_explanations_tenant_isolation ON source_sync_explanations
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT ON source_sync_explanations TO qms_app;

-- The agreed maximum age of the newest record of one source system. A tenant
-- may tighten or relax the limit per system; a feed that exceeds it is a broken
-- feed, not a quiet one.
CREATE TABLE IF NOT EXISTS source_freshness_policies (
    tenant_id       uuid        NOT NULL REFERENCES tenants (id),
    source_system   text        NOT NULL,
    max_age_seconds bigint      NOT NULL CHECK (max_age_seconds > 0),
    set_by_actor_id uuid        NOT NULL,
    set_at          timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, source_system)
);

ALTER TABLE source_freshness_policies ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_freshness_policies_tenant_isolation ON source_freshness_policies
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE ON source_freshness_policies TO qms_app;
