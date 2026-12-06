-- Final plan section 3 item 1 and section 9 gate 1: the data source
-- responsibility matrix.
--
-- A dataset may only support a quality decision when the platform can name the
-- business owner and the interface owner who answer for it, the master system
-- that owns the data, the access scope, the quality purpose, the retention
-- requirement and the risk level. Owners change, so the current entry is kept
-- updatable while every change is audited by the API.

CREATE TABLE IF NOT EXISTS source_responsibilities (
    tenant_id             uuid        NOT NULL REFERENCES tenants (id),
    source_system         text        NOT NULL CHECK (length(btrim(source_system)) > 0),
    dataset               text        NOT NULL CHECK (length(btrim(dataset)) > 0),
    master_system         text        NOT NULL CHECK (length(btrim(master_system)) > 0),
    business_owner        text        NOT NULL CHECK (length(btrim(business_owner)) > 0),
    interface_owner       text        NOT NULL CHECK (length(btrim(interface_owner)) > 0),
    access_scope          text        NOT NULL CHECK (length(btrim(access_scope)) > 0),
    quality_purpose       text        NOT NULL CHECK (length(btrim(quality_purpose)) > 0),
    retention_requirement text        NOT NULL CHECK (length(btrim(retention_requirement)) > 0),
    risk_level            text        NOT NULL CHECK (risk_level IN ('LOW', 'MEDIUM', 'HIGH', 'CRITICAL')),
    set_by_actor_id       uuid        NOT NULL,
    set_at                timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, source_system)
);

ALTER TABLE source_responsibilities ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_responsibilities_tenant_isolation ON source_responsibilities
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE ON source_responsibilities TO qms_app;
