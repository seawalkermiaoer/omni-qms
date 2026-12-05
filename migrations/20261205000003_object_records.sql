-- Registry-driven object records for the base objects that are not the
-- quality event chain.
--
-- The object registry stays the single source of truth for states,
-- transitions and required fields; these tables only store the records and
-- their append-only revision history.

CREATE TABLE IF NOT EXISTS object_records (
    id                  uuid PRIMARY KEY,
    tenant_id           uuid        NOT NULL REFERENCES tenants (id),
    object_type         text        NOT NULL,
    status              text        NOT NULL,
    version             integer     NOT NULL DEFAULT 1,
    payload             jsonb       NOT NULL DEFAULT '{}'::jsonb,
    linked_refs         jsonb       NOT NULL DEFAULT '[]'::jsonb,
    source_system       text,
    source_record_ref   text,
    created_by_actor_id uuid        NOT NULL,
    created_by_kind     text        NOT NULL,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS object_records_tenant_type_idx
    ON object_records (tenant_id, object_type, created_at DESC);

CREATE TABLE IF NOT EXISTS object_record_revisions (
    id                  uuid PRIMARY KEY,
    tenant_id           uuid        NOT NULL REFERENCES tenants (id),
    object_record_id    uuid        NOT NULL REFERENCES object_records (id),
    version             integer     NOT NULL,
    status              text        NOT NULL,
    payload             jsonb       NOT NULL,
    reason              text        NOT NULL,
    changed_by_actor_id uuid        NOT NULL,
    changed_by_kind     text        NOT NULL,
    created_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (object_record_id, version)
);

ALTER TABLE object_records ENABLE ROW LEVEL SECURITY;
CREATE POLICY object_records_tenant_isolation ON object_records
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE object_record_revisions ENABLE ROW LEVEL SECURITY;
CREATE POLICY object_record_revisions_tenant_isolation ON object_record_revisions
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE, DELETE ON object_records TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON object_record_revisions TO qms_app;
