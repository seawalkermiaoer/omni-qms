-- Final plan section 3 item 11 and section 6: the shipment block promise.
--
-- A source system may only be promised to block shipments when it intercepts a
-- concurrent shipment atomically, and an atomic capability is only accepted
-- together with the freeze-against-shipment race test that proves it. Where the
-- source system does not, a named rectification or a named on-site fallback has
-- to stand behind the hold. A containment action records whether the promise
-- was made, so a receipt can never create it afterwards.

CREATE TABLE IF NOT EXISTS source_interception (
    tenant_id                  uuid        NOT NULL REFERENCES tenants (id),
    source_system              text        NOT NULL CHECK (length(btrim(source_system)) > 0),
    capability                 text        NOT NULL CHECK (capability IN ('ATOMIC', 'NOT_ATOMIC', 'UNKNOWN')),
    concurrency_test_ref       text,
    remediation                text,
    onsite_fallback_owner      text,
    onsite_fallback_instruction text,
    set_by_actor_id            uuid        NOT NULL,
    set_at                     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, source_system)
);

ALTER TABLE source_interception ENABLE ROW LEVEL SECURITY;
CREATE POLICY source_interception_tenant_isolation ON source_interception
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE ON source_interception TO qms_app;

ALTER TABLE containment_actions
    ADD COLUMN IF NOT EXISTS shipment_block_promised boolean NOT NULL DEFAULT false;
