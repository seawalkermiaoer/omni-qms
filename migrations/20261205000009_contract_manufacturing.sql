-- Final plan section 7.8: contract manufacturing keeps both parties separate.
--
-- Each party is bound to its own actor, confirms for itself and keeps its own
-- retained copy. A contract or related change creates one regulatory report
-- obligation per party, addressed to that party's own county regulator and due
-- ten working days after the change. Nothing here can move the statutory
-- recall responsibility, which always stays with the principal.

CREATE TABLE IF NOT EXISTS contract_agreements (
    id                      uuid PRIMARY KEY,
    tenant_id               uuid        NOT NULL REFERENCES tenants (id),
    agreement_ref           text        NOT NULL,
    product_ref             text,
    quality_agreement_ref   text        NOT NULL,
    contracted_at           timestamptz NOT NULL,
    contractual_recall_party text
        CHECK (contractual_recall_party IN ('PRINCIPAL', 'CONTRACTOR')),
    status                  text        NOT NULL DEFAULT 'DRAFT'
        CHECK (status IN ('DRAFT', 'CONFIRMED', 'ENDED')),
    created_by_actor_id     uuid        NOT NULL,
    created_at              timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS contract_agreements_ref_idx
    ON contract_agreements (tenant_id, agreement_ref);

CREATE TABLE IF NOT EXISTS contract_party_bindings (
    id          uuid PRIMARY KEY,
    tenant_id   uuid        NOT NULL REFERENCES tenants (id),
    agreement_id uuid       NOT NULL,
    party_role  text        NOT NULL
        CHECK (party_role IN ('PRINCIPAL', 'CONTRACTOR')),
    party_ref   text        NOT NULL,
    actor_id    uuid        NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS contract_party_bindings_role_idx
    ON contract_party_bindings (tenant_id, agreement_id, party_role);

-- One actor may never represent both parties of the same agreement.
CREATE UNIQUE INDEX IF NOT EXISTS contract_party_bindings_actor_idx
    ON contract_party_bindings (tenant_id, agreement_id, actor_id);

CREATE TABLE IF NOT EXISTS contract_confirmations (
    id                uuid PRIMARY KEY,
    tenant_id         uuid        NOT NULL REFERENCES tenants (id),
    agreement_id      uuid        NOT NULL,
    party_role        text        NOT NULL
        CHECK (party_role IN ('PRINCIPAL', 'CONTRACTOR')),
    actor_id          uuid        NOT NULL,
    retained_copy_ref text        NOT NULL,
    confirmed_at      timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS contract_confirmations_role_idx
    ON contract_confirmations (tenant_id, agreement_id, party_role);

CREATE TABLE IF NOT EXISTS contract_evidence (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    agreement_id         uuid        NOT NULL,
    party_role           text        NOT NULL
        CHECK (party_role IN ('PRINCIPAL', 'CONTRACTOR')),
    evidence_kind        text        NOT NULL CHECK (evidence_kind IN (
        'PARTY_QUALIFICATION',
        'QUALITY_AGREEMENT',
        'CONTRACT_REPORT',
        'LABEL_REVIEW_VERSION',
        'PRINCIPAL_SUPERVISION',
        'CONTRACTOR_PRODUCTION_INSPECTION',
        'CONTRACTOR_OUTGOING_INSPECTION',
        'RETENTION_SAMPLE'
    )),
    ref_id               text        NOT NULL,
    version              text        NOT NULL DEFAULT '1',
    duty_basis           text,
    recorded_by_actor_id uuid        NOT NULL,
    created_at           timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS contract_evidence_agreement_idx
    ON contract_evidence (tenant_id, agreement_id);

CREATE TABLE IF NOT EXISTS regulatory_report_obligations (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    agreement_id         uuid        NOT NULL,
    party_role           text        NOT NULL
        CHECK (party_role IN ('PRINCIPAL', 'CONTRACTOR')),
    regulator_ref        text        NOT NULL,
    change_kind          text        NOT NULL,
    change_at            timestamptz NOT NULL,
    due_at               timestamptz NOT NULL,
    working_days         integer     NOT NULL,
    holidays             jsonb       NOT NULL DEFAULT '[]'::jsonb,
    reported_at          timestamptz,
    report_ref           text,
    reported_by_actor_id uuid,
    created_by_actor_id  uuid        NOT NULL,
    created_at           timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS regulatory_report_obligations_agreement_idx
    ON regulatory_report_obligations (tenant_id, agreement_id);

ALTER TABLE contract_agreements ENABLE ROW LEVEL SECURITY;
CREATE POLICY contract_agreements_tenant_isolation ON contract_agreements
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE contract_party_bindings ENABLE ROW LEVEL SECURITY;
CREATE POLICY contract_party_bindings_tenant_isolation ON contract_party_bindings
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE contract_confirmations ENABLE ROW LEVEL SECURITY;
CREATE POLICY contract_confirmations_tenant_isolation ON contract_confirmations
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE contract_evidence ENABLE ROW LEVEL SECURITY;
CREATE POLICY contract_evidence_tenant_isolation ON contract_evidence
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE regulatory_report_obligations ENABLE ROW LEVEL SECURITY;
CREATE POLICY regulatory_report_obligations_tenant_isolation ON regulatory_report_obligations
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE, DELETE ON contract_agreements TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON contract_party_bindings TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON contract_confirmations TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON contract_evidence TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON regulatory_report_obligations TO qms_app;
