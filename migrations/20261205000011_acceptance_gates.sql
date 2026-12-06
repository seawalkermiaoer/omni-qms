-- Final plan section 9: the five real-data acceptance gates.
--
-- A gate round records version, environment, sample, expected and actual
-- result. Defects belong to the gate and outlive the round that found them, a
-- sign-off belongs to the go-live gate, and a closure records which round
-- closed the gate. Nothing here is ever deleted.

CREATE TABLE IF NOT EXISTS acceptance_rounds (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    gate                 text        NOT NULL
        CHECK (gate IN ('DATA_INGESTION', 'QUALITY_EXECUTION', 'BUSINESS_CLOSURE',
                        'SECURITY_CONTINUITY', 'GO_LIVE_SIGNOFF')),
    round_no             bigint      NOT NULL CHECK (round_no > 0),
    version_text         text        NOT NULL,
    environment          text        NOT NULL,
    sample_ref           text        NOT NULL,
    owner_name           text        NOT NULL,
    evidence             jsonb       NOT NULL DEFAULT '[]'::jsonb,
    passed               boolean     NOT NULL,
    verdict              jsonb       NOT NULL,
    recorded_by_actor_id uuid        NOT NULL,
    created_at           timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS acceptance_rounds_identity_idx
    ON acceptance_rounds (tenant_id, gate, round_no);

CREATE TABLE IF NOT EXISTS acceptance_defects (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    gate                 text        NOT NULL
        CHECK (gate IN ('DATA_INGESTION', 'QUALITY_EXECUTION', 'BUSINESS_CLOSURE',
                        'SECURITY_CONTINUITY', 'GO_LIVE_SIGNOFF')),
    defect_ref           text        NOT NULL,
    severity             text        NOT NULL CHECK (severity IN ('LOW', 'MEDIUM', 'HIGH')),
    description          text        NOT NULL,
    owner_name           text        NOT NULL,
    resolved_at          timestamptz,
    resolved_by_actor_id uuid,
    waived_at            timestamptz,
    waiver_reason        text,
    waiver_approver      text,
    created_by_actor_id  uuid        NOT NULL,
    created_at           timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS acceptance_defects_identity_idx
    ON acceptance_defects (tenant_id, gate, defect_ref);

CREATE TABLE IF NOT EXISTS acceptance_sign_offs (
    id                    uuid PRIMARY KEY,
    tenant_id             uuid        NOT NULL REFERENCES tenants (id),
    gate                  text        NOT NULL
        CHECK (gate IN ('DATA_INGESTION', 'QUALITY_EXECUTION', 'BUSINESS_CLOSURE',
                        'SECURITY_CONTINUITY', 'GO_LIVE_SIGNOFF')),
    item                  text        NOT NULL
        CHECK (item IN ('INTENDED_USE', 'APPLICABLE_REGULATIONS', 'VALIDATION_SCOPE',
                        'OPERATING_SOP', 'FAILURE_ESCALATION', 'RETENTION_POLICY',
                        'ACCEPTANCE_REPORT')),
    statement             text        NOT NULL,
    approved_by_actor_id  uuid        NOT NULL,
    approved_at           timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS acceptance_sign_offs_identity_idx
    ON acceptance_sign_offs (tenant_id, gate, item);

CREATE TABLE IF NOT EXISTS acceptance_gate_closures (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    gate                 text        NOT NULL
        CHECK (gate IN ('DATA_INGESTION', 'QUALITY_EXECUTION', 'BUSINESS_CLOSURE',
                        'SECURITY_CONTINUITY', 'GO_LIVE_SIGNOFF')),
    round_no             bigint      NOT NULL CHECK (round_no > 0),
    closed_by_actor_id   uuid        NOT NULL,
    closed_at            timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS acceptance_gate_closures_identity_idx
    ON acceptance_gate_closures (tenant_id, gate);

CREATE TABLE IF NOT EXISTS acceptance_baselines (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    metric_name          text        NOT NULL,
    numerator            double precision,
    denominator          double precision,
    observation_days     bigint,
    baseline_rate        double precision,
    measured_at          timestamptz NOT NULL DEFAULT now(),
    recorded_by_actor_id uuid        NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS acceptance_baselines_identity_idx
    ON acceptance_baselines (tenant_id, metric_name);

ALTER TABLE acceptance_rounds ENABLE ROW LEVEL SECURITY;
CREATE POLICY acceptance_rounds_tenant_isolation ON acceptance_rounds
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE acceptance_defects ENABLE ROW LEVEL SECURITY;
CREATE POLICY acceptance_defects_tenant_isolation ON acceptance_defects
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE acceptance_sign_offs ENABLE ROW LEVEL SECURITY;
CREATE POLICY acceptance_sign_offs_tenant_isolation ON acceptance_sign_offs
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE acceptance_gate_closures ENABLE ROW LEVEL SECURITY;
CREATE POLICY acceptance_gate_closures_tenant_isolation ON acceptance_gate_closures
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE acceptance_baselines ENABLE ROW LEVEL SECURITY;
CREATE POLICY acceptance_baselines_tenant_isolation ON acceptance_baselines
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE, DELETE ON acceptance_rounds TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON acceptance_defects TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON acceptance_sign_offs TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON acceptance_gate_closures TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON acceptance_baselines TO qms_app;
