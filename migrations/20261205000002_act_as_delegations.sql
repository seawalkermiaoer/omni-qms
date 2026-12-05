-- OMNI-QMS Act-As delegation (final plan section 4, permission contract).
--
-- A delegation is a server-side grant from a human principal to an NHI agent.
-- It is referenced by id only; it never carries an identity assertion, so the
-- caller-controlled identity guard stays untouched. The grant is bounded by
-- action, object type, expiry and revocation, and it may never exceed the
-- delegator's own gate.

CREATE TABLE IF NOT EXISTS act_as_delegations (
    id                  uuid PRIMARY KEY,
    tenant_id           uuid        NOT NULL REFERENCES tenants (id),
    delegator_actor_id  uuid        NOT NULL REFERENCES actors (id),
    delegate_actor_id   uuid        NOT NULL REFERENCES actors (id),
    actions             text[]      NOT NULL,
    object_types        text[]      NOT NULL,
    reason              text        NOT NULL,
    created_at          timestamptz NOT NULL DEFAULT now(),
    expires_at          timestamptz NOT NULL,
    revoked_at          timestamptz,
    CHECK (cardinality(actions) > 0),
    CHECK (cardinality(object_types) > 0),
    CHECK (delegator_actor_id <> delegate_actor_id),
    CHECK (expires_at > created_at)
);

CREATE INDEX IF NOT EXISTS act_as_delegations_delegate_idx
    ON act_as_delegations (tenant_id, delegate_actor_id);

CREATE INDEX IF NOT EXISTS act_as_delegations_delegator_idx
    ON act_as_delegations (tenant_id, delegator_actor_id);

ALTER TABLE act_as_delegations ENABLE ROW LEVEL SECURITY;

CREATE POLICY act_as_delegations_tenant_isolation ON act_as_delegations
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'qms_app') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON act_as_delegations TO qms_app;
    END IF;
END $$;
