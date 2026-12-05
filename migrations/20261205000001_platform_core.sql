-- OMNI-QMS platform and core schema.
--
-- Design notes (final plan sections 2, 3, 5, 6, 7, 8):
--   * Every tenant table carries tenant_id and is protected by PostgreSQL row
--     level security. The application connects as a non-superuser role that
--     cannot bypass RLS; the tenant is set per transaction from the
--     authenticated server-side context only.
--   * Audit, source record versions, evidence snapshots, signatures, revisions,
--     containment receipts and recall quantity snapshots are append-only.
--   * Login and session resolution run through SECURITY DEFINER functions
--     because the tenant is not yet known at that point.

-- ---------------------------------------------------------------- helpers --

CREATE OR REPLACE FUNCTION qms_current_tenant() RETURNS uuid
LANGUAGE plpgsql STABLE AS $$
DECLARE
    raw text;
BEGIN
    raw := current_setting('app.tenant_id', true);
    IF raw IS NULL OR raw = '' THEN
        RETURN NULL;
    END IF;
    RETURN raw::uuid;
EXCEPTION WHEN invalid_text_representation THEN
    RETURN NULL;
END;
$$;

CREATE OR REPLACE FUNCTION qms_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'table % is append-only: % is not permitted', TG_TABLE_NAME, TG_OP
        USING ERRCODE = '42501';
END;
$$;

-- --------------------------------------------------------------- platform --

CREATE TABLE IF NOT EXISTS tenants (
    id            uuid PRIMARY KEY,
    code          text        NOT NULL,
    name          text        NOT NULL,
    status        text        NOT NULL DEFAULT 'ACTIVE',
    is_demo       boolean     NOT NULL DEFAULT false,
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (code)
);

CREATE TABLE IF NOT EXISTS actors (
    id                     uuid PRIMARY KEY,
    tenant_id              uuid        NOT NULL REFERENCES tenants (id),
    kind                   text        NOT NULL CHECK (kind IN ('HUMAN', 'AGENT', 'SYSTEM')),
    display_name           text        NOT NULL,
    email                  text,
    max_gate               text        NOT NULL CHECK (max_gate IN ('G0', 'G1', 'G2', 'G3')),
    roles                  text[]      NOT NULL DEFAULT '{}',
    allowed_source_systems text[]      NOT NULL DEFAULT '{}',
    is_demo                boolean     NOT NULL DEFAULT false,
    active                 boolean     NOT NULL DEFAULT true,
    created_at             timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, email)
);

CREATE TABLE IF NOT EXISTS auth_credentials (
    actor_id     uuid PRIMARY KEY REFERENCES actors (id),
    tenant_id    uuid        NOT NULL REFERENCES tenants (id),
    password_hash text       NOT NULL,
    algorithm    text        NOT NULL DEFAULT 'argon2id',
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS sessions (
    id          uuid PRIMARY KEY,
    tenant_id   uuid        NOT NULL REFERENCES tenants (id),
    actor_id    uuid        NOT NULL REFERENCES actors (id),
    token_hash  text        NOT NULL UNIQUE,
    issued_at   timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    revoked_at  timestamptz
);

CREATE TABLE IF NOT EXISTS object_contracts (
    name            text PRIMARY KEY,
    version         text        NOT NULL,
    description     text        NOT NULL,
    workflow_status text        NOT NULL CHECK (workflow_status IN ('IMPLEMENTED', 'REGISTERED_ONLY')),
    source_systems  jsonb       NOT NULL DEFAULT '[]'::jsonb,
    states          jsonb       NOT NULL DEFAULT '[]'::jsonb,
    initial_state   text        NOT NULL,
    transitions     jsonb       NOT NULL DEFAULT '[]'::jsonb,
    required_fields jsonb       NOT NULL DEFAULT '[]'::jsonb,
    traits          jsonb       NOT NULL DEFAULT '[]'::jsonb,
    schema          jsonb       NOT NULL DEFAULT '{}'::jsonb,
    updated_at      timestamptz NOT NULL DEFAULT now()
);

-- ------------------------------------------------------------------ core --

CREATE TABLE IF NOT EXISTS controlled_documents (
    id               uuid PRIMARY KEY,
    tenant_id        uuid        NOT NULL REFERENCES tenants (id),
    doc_no           text        NOT NULL,
    title            text        NOT NULL,
    version          text        NOT NULL,
    status           text        NOT NULL,
    category         text        NOT NULL,
    content_hash     text        NOT NULL,
    applicable       boolean     NOT NULL DEFAULT true,
    applicable_from  timestamptz,
    applicable_until timestamptz,
    effective_at     timestamptz,
    superseded_by    uuid,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, doc_no, version)
);

CREATE TABLE IF NOT EXISTS source_records (
    id                  uuid PRIMARY KEY,
    tenant_id           uuid        NOT NULL REFERENCES tenants (id),
    source_system       text        NOT NULL,
    source_record_id    text        NOT NULL,
    current_version     integer     NOT NULL DEFAULT 1,
    site_id             text        NOT NULL,
    object_type         text,
    object_id           uuid,
    latest_payload_hash text        NOT NULL,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, source_system, source_record_id)
);

CREATE TABLE IF NOT EXISTS source_record_versions (
    id                uuid PRIMARY KEY,
    tenant_id         uuid        NOT NULL REFERENCES tenants (id),
    source_record_id  uuid        NOT NULL REFERENCES source_records (id),
    version           integer     NOT NULL,
    source_version    text        NOT NULL,
    occurred_at       timestamptz NOT NULL,
    ingested_at       timestamptz NOT NULL DEFAULT now(),
    unit              text        NOT NULL,
    payload           jsonb       NOT NULL,
    payload_hash      text        NOT NULL,
    sync_run_id       text        NOT NULL,
    correction_reason text,
    impact_assessment jsonb,
    created_by_actor  uuid,
    created_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, source_record_id, version)
);

CREATE TABLE IF NOT EXISTS quality_events (
    id                  uuid PRIMARY KEY,
    tenant_id           uuid        NOT NULL REFERENCES tenants (id),
    event_no            text        NOT NULL,
    title               text        NOT NULL,
    description         text        NOT NULL DEFAULT '',
    severity            text        NOT NULL,
    status              text        NOT NULL,
    origin              text        NOT NULL,
    site_id             text        NOT NULL,
    trait_ref           text,
    trait_payload       jsonb,
    rule_id             text,
    citations           jsonb       NOT NULL DEFAULT '[]'::jsonb,
    source_refs         jsonb       NOT NULL DEFAULT '[]'::jsonb,
    created_by_actor_id uuid        NOT NULL,
    created_by_kind     text        NOT NULL,
    version             integer     NOT NULL DEFAULT 1,
    closed_at           timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, event_no)
);

CREATE TABLE IF NOT EXISTS quality_event_source_links (
    tenant_id        uuid        NOT NULL REFERENCES tenants (id),
    event_id         uuid        NOT NULL REFERENCES quality_events (id),
    source_record_id uuid        NOT NULL REFERENCES source_records (id),
    link_reason      text        NOT NULL,
    linked_at        timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, event_id, source_record_id)
);

CREATE TABLE IF NOT EXISTS event_revisions (
    id                uuid PRIMARY KEY,
    tenant_id         uuid        NOT NULL REFERENCES tenants (id),
    event_id          uuid        NOT NULL REFERENCES quality_events (id),
    version_from      integer     NOT NULL,
    version_to        integer     NOT NULL,
    reason_for_change text        NOT NULL,
    diff              jsonb       NOT NULL,
    actor_id          uuid        NOT NULL,
    created_at        timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS containment_actions (
    id                    uuid PRIMARY KEY,
    tenant_id             uuid        NOT NULL REFERENCES tenants (id),
    event_id              uuid        NOT NULL REFERENCES quality_events (id),
    action_type           text        NOT NULL,
    hold_reason           text        NOT NULL,
    target_source_system  text        NOT NULL,
    target_ref            text        NOT NULL,
    quantity              bigint,
    unit                  text,
    deadline_at           timestamptz NOT NULL,
    status                text        NOT NULL DEFAULT 'PENDING',
    command_id            text        NOT NULL,
    outbox_message_id     uuid,
    requested_by_actor_id uuid        NOT NULL,
    requested_at          timestamptz NOT NULL DEFAULT now(),
    acknowledged_at       timestamptz,
    verified_at           timestamptz,
    failed_at             timestamptz,
    released_at           timestamptz,
    released_by_actor_id  uuid,
    last_ack              jsonb,
    created_at            timestamptz NOT NULL DEFAULT now(),
    updated_at            timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, command_id)
);

CREATE TABLE IF NOT EXISTS containment_acks (
    id              uuid PRIMARY KEY,
    tenant_id       uuid        NOT NULL REFERENCES tenants (id),
    action_id       uuid        NOT NULL REFERENCES containment_actions (id),
    command_id      text        NOT NULL,
    source_system   text        NOT NULL,
    reported_status text        NOT NULL,
    actual_state    text        NOT NULL,
    evidence        jsonb       NOT NULL DEFAULT '[]'::jsonb,
    resulting_state text        NOT NULL,
    received_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS capas (
    id                             uuid PRIMARY KEY,
    tenant_id                      uuid        NOT NULL REFERENCES tenants (id),
    event_id                       uuid,
    title                          text        NOT NULL,
    root_cause                     text        NOT NULL,
    root_cause_evidence            jsonb       NOT NULL DEFAULT '[]'::jsonb,
    criteria                       text        NOT NULL,
    metric                         text        NOT NULL,
    observation_window_start       timestamptz NOT NULL,
    observation_window_end         timestamptz NOT NULL,
    owner_actor_id                 uuid        NOT NULL,
    reviewer_actor_id              uuid        NOT NULL,
    due_date                       timestamptz,
    status                         text        NOT NULL DEFAULT 'IN_PROGRESS',
    reopened_count                 integer     NOT NULL DEFAULT 0,
    effectiveness_outcome          text,
    effectiveness_evidence         jsonb       NOT NULL DEFAULT '[]'::jsonb,
    effectiveness_reviewer_actor   uuid,
    effectiveness_reviewed_at      timestamptz,
    effectiveness_metric_result    text,
    created_by_actor_id            uuid        NOT NULL,
    created_at                     timestamptz NOT NULL DEFAULT now(),
    updated_at                     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS recalls (
    id                  uuid PRIMARY KEY,
    tenant_id           uuid        NOT NULL REFERENCES tenants (id),
    recall_no           text        NOT NULL,
    recall_level        text        NOT NULL,
    scope               text        NOT NULL,
    status              text        NOT NULL DEFAULT 'OPEN',
    started_at          timestamptz NOT NULL,
    created_by_actor_id uuid        NOT NULL,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, recall_no)
);

CREATE TABLE IF NOT EXISTS recall_quantity_snapshots (
    id                uuid PRIMARY KEY,
    tenant_id         uuid        NOT NULL REFERENCES tenants (id),
    recall_id         uuid        NOT NULL REFERENCES recalls (id),
    as_of             timestamptz NOT NULL,
    affected_quantity bigint      NOT NULL,
    unit              text        NOT NULL,
    difference        bigint      NOT NULL,
    balanced          boolean     NOT NULL,
    categories        jsonb       NOT NULL,
    allocations       jsonb       NOT NULL,
    explanations      jsonb       NOT NULL DEFAULT '[]'::jsonb,
    created_by_actor  uuid        NOT NULL,
    created_at        timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS recall_lot_allocations (
    tenant_id  uuid        NOT NULL REFERENCES tenants (id),
    recall_id  uuid        NOT NULL REFERENCES recalls (id),
    lot_ref    text        NOT NULL,
    quantity   bigint      NOT NULL,
    unit       text        NOT NULL,
    category   text        NOT NULL,
    snapshot_id uuid       NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, recall_id, lot_ref)
);

CREATE TABLE IF NOT EXISTS audit_records (
    id             uuid PRIMARY KEY,
    tenant_id      uuid        NOT NULL REFERENCES tenants (id),
    seq            bigint      NOT NULL,
    occurred_at    timestamptz NOT NULL,
    actor_kind     text        NOT NULL,
    actor_id       uuid        NOT NULL,
    action         text        NOT NULL,
    category       text        NOT NULL,
    object_type    text,
    object_id      uuid,
    request_id     uuid,
    correlation_id uuid,
    payload        jsonb       NOT NULL DEFAULT '{}'::jsonb,
    prev_hash      text        NOT NULL,
    record_hash    text        NOT NULL,
    UNIQUE (tenant_id, seq)
);

CREATE TABLE IF NOT EXISTS signatures (
    id               uuid PRIMARY KEY,
    tenant_id        uuid        NOT NULL REFERENCES tenants (id),
    object_type      text        NOT NULL,
    object_id        uuid        NOT NULL,
    object_version   integer     NOT NULL,
    signer_actor_id  uuid        NOT NULL,
    signer_kind      text        NOT NULL,
    signing_meaning  text        NOT NULL,
    record_digest    text        NOT NULL,
    audit_record_id  uuid        NOT NULL REFERENCES audit_records (id),
    request_id       uuid,
    signed_at        timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS evidence_snapshots (
    id                    uuid PRIMARY KEY,
    tenant_id             uuid        NOT NULL REFERENCES tenants (id),
    object_type           text        NOT NULL,
    object_id             uuid        NOT NULL,
    source_record_id      uuid,
    source_record_version integer,
    payload_hash          text        NOT NULL,
    payload               jsonb       NOT NULL,
    signature_id          uuid REFERENCES signatures (id),
    captured_by_actor_id  uuid        NOT NULL,
    captured_at           timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS outbox_messages (
    id           uuid PRIMARY KEY,
    tenant_id    uuid        NOT NULL REFERENCES tenants (id),
    cloudevent   jsonb       NOT NULL,
    status       text        NOT NULL DEFAULT 'PENDING',
    attempts     integer     NOT NULL DEFAULT 0,
    created_at   timestamptz NOT NULL DEFAULT now(),
    published_at timestamptz
);

CREATE TABLE IF NOT EXISTS idempotency_keys (
    tenant_id       uuid        NOT NULL REFERENCES tenants (id),
    key             text        NOT NULL,
    method          text        NOT NULL,
    path            text        NOT NULL,
    fingerprint     text        NOT NULL,
    response_status integer,
    response_body   jsonb,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, key)
);

-- ------------------------------------------------------- append-only guards --

CREATE TRIGGER trg_audit_records_append_only
    BEFORE UPDATE OR DELETE ON audit_records
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

CREATE TRIGGER trg_source_record_versions_append_only
    BEFORE UPDATE OR DELETE ON source_record_versions
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

CREATE TRIGGER trg_evidence_snapshots_append_only
    BEFORE UPDATE OR DELETE ON evidence_snapshots
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

CREATE TRIGGER trg_signatures_append_only
    BEFORE UPDATE OR DELETE ON signatures
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

CREATE TRIGGER trg_event_revisions_append_only
    BEFORE UPDATE OR DELETE ON event_revisions
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

CREATE TRIGGER trg_containment_acks_append_only
    BEFORE UPDATE OR DELETE ON containment_acks
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

CREATE TRIGGER trg_recall_quantity_snapshots_append_only
    BEFORE UPDATE OR DELETE ON recall_quantity_snapshots
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

-- -------------------------------------------------------- row level security --

DO $$
DECLARE
    t text;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'tenants',
        'actors',
        'auth_credentials',
        'sessions',
        'controlled_documents',
        'source_records',
        'source_record_versions',
        'quality_events',
        'quality_event_source_links',
        'event_revisions',
        'containment_actions',
        'containment_acks',
        'capas',
        'recalls',
        'recall_quantity_snapshots',
        'recall_lot_allocations',
        'audit_records',
        'signatures',
        'evidence_snapshots',
        'outbox_messages',
        'idempotency_keys'
    ]
    LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    END LOOP;
END $$;

-- tenants is keyed by id rather than tenant_id.
CREATE POLICY tenants_tenant_isolation ON tenants
    USING (id = qms_current_tenant())
    WITH CHECK (id = qms_current_tenant());

DO $$
DECLARE
    t text;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'actors',
        'auth_credentials',
        'sessions',
        'controlled_documents',
        'source_records',
        'source_record_versions',
        'quality_events',
        'quality_event_source_links',
        'event_revisions',
        'containment_actions',
        'containment_acks',
        'capas',
        'recalls',
        'recall_quantity_snapshots',
        'recall_lot_allocations',
        'audit_records',
        'signatures',
        'evidence_snapshots',
        'outbox_messages',
        'idempotency_keys'
    ]
    LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I USING (tenant_id = qms_current_tenant()) WITH CHECK (tenant_id = qms_current_tenant())',
            t || '_tenant_isolation', t);
    END LOOP;
END $$;

-- The object registry is platform metadata, not tenant data, but it is still
-- protected by row level security with an explicit policy.
ALTER TABLE object_contracts ENABLE ROW LEVEL SECURITY;
CREATE POLICY object_contracts_read ON object_contracts
    USING (true) WITH CHECK (true);

-- ---------------------------------------------- cross-tenant auth resolution --

CREATE OR REPLACE FUNCTION qms_login_lookup(p_email text)
RETURNS TABLE (
    actor_id               uuid,
    tenant_id              uuid,
    kind                   text,
    display_name           text,
    max_gate               text,
    roles                  text[],
    allowed_source_systems text[],
    is_demo                boolean,
    active                 boolean,
    password_hash          text
)
LANGUAGE sql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
    SELECT a.id,
           a.tenant_id,
           a.kind,
           a.display_name,
           a.max_gate,
           a.roles,
           a.allowed_source_systems,
           a.is_demo,
           a.active,
           c.password_hash
      FROM actors a
      JOIN auth_credentials c ON c.actor_id = a.id AND c.tenant_id = a.tenant_id
     WHERE a.email = p_email
     ORDER BY a.created_at
     LIMIT 1;
$$;

CREATE OR REPLACE FUNCTION qms_session_resolve(p_token_hash text)
RETURNS TABLE (
    session_id             uuid,
    actor_id               uuid,
    tenant_id              uuid,
    kind                   text,
    display_name           text,
    max_gate               text,
    roles                  text[],
    allowed_source_systems text[],
    is_demo                boolean,
    active                 boolean,
    expires_at             timestamptz
)
LANGUAGE sql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
    SELECT s.id,
           a.id,
           a.tenant_id,
           a.kind,
           a.display_name,
           a.max_gate,
           a.roles,
           a.allowed_source_systems,
           a.is_demo,
           a.active,
           s.expires_at
      FROM sessions s
      JOIN actors a ON a.id = s.actor_id AND a.tenant_id = s.tenant_id
     WHERE s.token_hash = p_token_hash
       AND s.revoked_at IS NULL;
$$;

-- ------------------------------------------------------------------ grants --

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'qms_app') THEN
        GRANT USAGE ON SCHEMA public TO qms_app;
        GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO qms_app;
        GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO qms_app;
    END IF;
END $$;
