-- Final plan section 3 items 3 and 8: the source data contract.
--
-- A dataset may only carry a quality decision when the tenant has agreed what
-- a record must contain, what the completeness ratio is divided by, how fresh
-- the data has to be for the risk level of the dataset and how far back history
-- has to reach. The current contract is updatable; every change is audited by
-- the API.

CREATE TABLE IF NOT EXISTS source_data_contracts (
    tenant_id                uuid        NOT NULL REFERENCES tenants (id),
    source_system            text        NOT NULL CHECK (length(btrim(source_system)) > 0),
    dataset                  text        NOT NULL CHECK (length(btrim(dataset)) > 0),
    risk_level               text        NOT NULL CHECK (risk_level IN ('LOW', 'MEDIUM', 'HIGH', 'CRITICAL')),
    required_fields          jsonb       NOT NULL CHECK (jsonb_typeof(required_fields) = 'array'),
    mapped_fields            jsonb       NOT NULL CHECK (jsonb_typeof(mapped_fields) = 'array'),
    denominator              text        NOT NULL CHECK (denominator IN ('DECLARED_RECORDS', 'INGESTED_RECORDS')),
    minimum_completeness_bps bigint      NOT NULL CHECK (minimum_completeness_bps BETWEEN 1 AND 10000),
    max_age_seconds          bigint      CHECK (max_age_seconds IS NULL OR max_age_seconds > 0),
    history_from             timestamptz,
    history_to               timestamptz,
    set_by_actor_id          uuid        NOT NULL,
    set_at                   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, source_system)
);

ALTER TABLE source_data_contracts ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_data_contracts_tenant_isolation ON source_data_contracts
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE ON source_data_contracts TO qms_app;
