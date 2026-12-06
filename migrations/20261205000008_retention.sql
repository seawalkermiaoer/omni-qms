-- Final plan section 8: versioned retention rules, legal holds and disposal
-- approvals.
--
-- Retention is never a single system-wide period: a rule is scoped by record
-- category, product and entity and carries the regulation version it was
-- written for. A hold blocks disposal even after the longest retention has
-- elapsed, and a disposal approval is recorded without deleting any evidence.

CREATE TABLE IF NOT EXISTS retention_rules (
    id                      uuid PRIMARY KEY,
    tenant_id               uuid        NOT NULL REFERENCES tenants (id),
    record_category         text        NOT NULL,
    product_ref             text,
    entity_ref              text,
    regulation_ref          text        NOT NULL,
    version                 integer     NOT NULL,
    months_after_shelf_life integer,
    minimum_years           integer,
    created_by_actor_id     uuid        NOT NULL,
    created_at              timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT retention_rules_requirement_chk CHECK (
        (months_after_shelf_life IS NOT NULL AND months_after_shelf_life >= 0)
        OR (minimum_years IS NOT NULL AND minimum_years >= 0)
    )
);

CREATE UNIQUE INDEX IF NOT EXISTS retention_rules_scope_version_idx
    ON retention_rules (
        tenant_id,
        record_category,
        COALESCE(product_ref, ''),
        COALESCE(entity_ref, ''),
        regulation_ref,
        version
    );

CREATE TABLE IF NOT EXISTS retention_holds (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    object_type          text        NOT NULL,
    object_id            uuid        NOT NULL,
    hold_kind            text        NOT NULL
        CHECK (hold_kind IN ('LEGAL_HOLD', 'INVESTIGATION')),
    reason               text        NOT NULL,
    placed_by_actor_id   uuid        NOT NULL,
    placed_at            timestamptz NOT NULL DEFAULT now(),
    released_at          timestamptz,
    released_by_actor_id uuid,
    release_reason       text
);

CREATE INDEX IF NOT EXISTS retention_holds_object_idx
    ON retention_holds (tenant_id, object_type, object_id);

CREATE TABLE IF NOT EXISTS retention_disposals (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    object_type          text        NOT NULL,
    object_id            uuid        NOT NULL,
    reason               text        NOT NULL,
    retain_until         timestamptz NOT NULL,
    applied_rules        jsonb       NOT NULL DEFAULT '[]'::jsonb,
    approved_by_actor_id uuid        NOT NULL,
    approved_at          timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS retention_disposals_object_idx
    ON retention_disposals (tenant_id, object_type, object_id);

ALTER TABLE retention_rules ENABLE ROW LEVEL SECURITY;
CREATE POLICY retention_rules_tenant_isolation ON retention_rules
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE retention_holds ENABLE ROW LEVEL SECURITY;
CREATE POLICY retention_holds_tenant_isolation ON retention_holds
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE retention_disposals ENABLE ROW LEVEL SECURITY;
CREATE POLICY retention_disposals_tenant_isolation ON retention_disposals
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE, DELETE ON retention_rules TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON retention_holds TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON retention_disposals TO qms_app;
