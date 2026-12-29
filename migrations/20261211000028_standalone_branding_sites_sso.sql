-- Standalone deployment branding, first-class multi-factory sites,
-- enterprise SSO (DingTalk / Feishu / WeCom) and independent G3 signing password.

-- -------------------------------------------------------- tenant_branding --

CREATE TABLE IF NOT EXISTS tenant_branding (
    tenant_id           uuid PRIMARY KEY REFERENCES tenants (id),
    display_name        text,
    short_name          text,
    subtitle            text,
    logo_badge          text,
    updated_at          timestamptz NOT NULL DEFAULT now(),
    updated_by_actor_id uuid,
    FOREIGN KEY (tenant_id, updated_by_actor_id) REFERENCES actors (tenant_id, id)
);

-- ------------------------------------------------------------------ sites --

CREATE TABLE IF NOT EXISTS sites (
    id          uuid PRIMARY KEY,
    tenant_id   uuid        NOT NULL REFERENCES tenants (id),
    code        text        NOT NULL CHECK (code ~ '^[A-Za-z0-9_-]{1,64}$'),
    name        text        NOT NULL CHECK (btrim(name) <> ''),
    short_name  text,
    status      text        NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'INACTIVE')),
    metadata    jsonb       NOT NULL DEFAULT '{}'::jsonb,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, code)
);

CREATE INDEX IF NOT EXISTS idx_sites_tenant_status
    ON sites (tenant_id, status, code);

-- ---------------------------------------------------------- sso_providers --

CREATE TABLE IF NOT EXISTS sso_providers (
    id                  uuid PRIMARY KEY,
    tenant_id           uuid        NOT NULL REFERENCES tenants (id),
    provider            text        NOT NULL CHECK (provider IN ('DINGTALK', 'FEISHU', 'WECOM')),
    enabled             boolean     NOT NULL DEFAULT false,
    display_name        text,
    client_id           text        NOT NULL,
    client_secret_enc   bytea       NOT NULL,
    client_secret_nonce bytea       NOT NULL,
    corp_id             text,
    agent_id            text,
    extra_config        jsonb       NOT NULL DEFAULT '{}'::jsonb,
    updated_at          timestamptz NOT NULL DEFAULT now(),
    updated_by_actor_id uuid,
    UNIQUE (tenant_id, provider),
    FOREIGN KEY (tenant_id, updated_by_actor_id) REFERENCES actors (tenant_id, id)
);

-- ---------------------------------------------- actor_external_identities --

CREATE TABLE IF NOT EXISTS actor_external_identities (
    id                uuid PRIMARY KEY,
    tenant_id         uuid        NOT NULL REFERENCES tenants (id),
    actor_id          uuid        NOT NULL,
    provider          text        NOT NULL CHECK (provider IN ('DINGTALK', 'FEISHU', 'WECOM')),
    external_subject  text        NOT NULL CHECK (btrim(external_subject) <> ''),
    external_union_id text,
    external_email    text,
    bound_by          text        NOT NULL CHECK (bound_by IN ('AUTO_EMAIL', 'ADMIN_MANUAL')),
    bound_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, provider, external_subject),
    UNIQUE (tenant_id, provider, actor_id),
    FOREIGN KEY (tenant_id, actor_id) REFERENCES actors (tenant_id, id)
);

CREATE INDEX IF NOT EXISTS idx_actor_ext_id_actor
    ON actor_external_identities (tenant_id, actor_id);

-- -------------------------------------------------------- sso_auth_states --

CREATE TABLE IF NOT EXISTS sso_auth_states (
    state_hash    text PRIMARY KEY,
    tenant_id     uuid        NOT NULL REFERENCES tenants (id),
    provider      text        NOT NULL CHECK (provider IN ('DINGTALK', 'FEISHU', 'WECOM')),
    nonce         text        NOT NULL,
    redirect_path text        NOT NULL DEFAULT '/',
    expires_at    timestamptz NOT NULL,
    consumed_at   timestamptz
);

CREATE INDEX IF NOT EXISTS idx_sso_auth_states_expires
    ON sso_auth_states (expires_at);

-- --------------------------------------------------- sso_exchange_tickets --

CREATE TABLE IF NOT EXISTS sso_exchange_tickets (
    ticket_hash text PRIMARY KEY,
    tenant_id   uuid        NOT NULL REFERENCES tenants (id),
    actor_id    uuid        NOT NULL,
    provider    text        NOT NULL CHECK (provider IN ('DINGTALK', 'FEISHU', 'WECOM')),
    expires_at  timestamptz NOT NULL,
    consumed_at timestamptz,
    FOREIGN KEY (tenant_id, actor_id) REFERENCES actors (tenant_id, id)
);

CREATE INDEX IF NOT EXISTS idx_sso_exchange_tickets_expires
    ON sso_exchange_tickets (expires_at);

-- ---------------------------------------------- existing table extensions --

CREATE UNIQUE INDEX IF NOT EXISTS uq_actors_tenant_active_email
    ON actors (tenant_id, lower(btrim(email)))
    WHERE email IS NOT NULL AND active = true;

ALTER TABLE auth_credentials ALTER COLUMN password_hash DROP NOT NULL;
ALTER TABLE auth_credentials ADD COLUMN IF NOT EXISTS signing_password_hash text;
ALTER TABLE auth_credentials ADD COLUMN IF NOT EXISTS signing_password_updated_at timestamptz;
ALTER TABLE auth_credentials
    DROP CONSTRAINT IF EXISTS chk_auth_credentials_any_secret;
ALTER TABLE auth_credentials
    ADD CONSTRAINT chk_auth_credentials_any_secret
    CHECK (password_hash IS NOT NULL OR signing_password_hash IS NOT NULL);

ALTER TABLE sessions
    ADD COLUMN IF NOT EXISTS auth_method text NOT NULL DEFAULT 'PASSWORD'
    CHECK (auth_method IN ('PASSWORD', 'SSO'));

ALTER TABLE object_records ADD COLUMN IF NOT EXISTS site_id text;
CREATE INDEX IF NOT EXISTS idx_object_records_tenant_type_site
    ON object_records (tenant_id, object_type, site_id, updated_at DESC);

DROP POLICY IF EXISTS object_records_tenant_isolation ON object_records;
CREATE POLICY object_records_tenant_isolation ON object_records
    USING (tenant_id = qms_current_tenant() AND (site_id IS NULL OR qms_site_allowed(site_id)))
    WITH CHECK (tenant_id = qms_current_tenant() AND (site_id IS NULL OR qms_site_allowed(site_id)));

DROP POLICY IF EXISTS object_record_revisions_tenant_isolation ON object_record_revisions;
CREATE POLICY object_record_revisions_tenant_isolation ON object_record_revisions
    USING (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM object_records r
                        WHERE r.id = object_record_revisions.object_record_id
                          AND r.tenant_id = object_record_revisions.tenant_id))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM object_records r
                        WHERE r.id = object_record_revisions.object_record_id
                          AND r.tenant_id = object_record_revisions.tenant_id));

-- ------------------------------------------- RLS + FORCE RLS on new tables --

DO $$
DECLARE
    t text;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'tenant_branding',
        'sites',
        'sso_providers',
        'actor_external_identities',
        'sso_auth_states',
        'sso_exchange_tickets'
    ]
    LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format('DROP POLICY IF EXISTS %I ON %I', t || '_tenant_isolation', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I USING (tenant_id = qms_current_tenant()) WITH CHECK (tenant_id = qms_current_tenant())',
            t || '_tenant_isolation', t
        );
    END LOOP;
END $$;

-- ---------------------------------------------- updated auth SQL functions --

DROP FUNCTION IF EXISTS qms_login_lookup(text, text);
CREATE FUNCTION qms_login_lookup(p_company_name text, p_email text)
RETURNS TABLE (
    actor_id               uuid,
    tenant_id              uuid,
    kind                   text,
    display_name           text,
    email                  text,
    max_gate               text,
    roles                  text[],
    allowed_source_systems text[],
    site_scope             text[],
    is_demo                boolean,
    active                 boolean,
    tenant_status          text,
    password_hash          text
)
LANGUAGE sql
SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
    SELECT a.id,
           a.tenant_id,
           a.kind,
           a.display_name,
           a.email,
           a.max_gate,
           a.roles,
           a.allowed_source_systems,
           a.site_scope,
           a.is_demo OR t.is_demo,
           a.active,
           t.status,
           c.password_hash
      FROM public.tenants t
      JOIN public.actors a ON a.tenant_id = t.id
      JOIN public.auth_credentials c ON c.actor_id = a.id AND c.tenant_id = a.tenant_id
     WHERE btrim(t.name) = btrim(p_company_name)
       AND btrim(p_company_name) <> ''
       AND lower(btrim(a.email)) = lower(btrim(p_email))
       AND a.kind = 'HUMAN'
       AND c.password_hash IS NOT NULL;
$$;

DROP FUNCTION IF EXISTS qms_session_resolve(text);
CREATE FUNCTION qms_session_resolve(p_token_hash text)
RETURNS TABLE (
    session_id             uuid,
    actor_id               uuid,
    tenant_id              uuid,
    kind                   text,
    display_name           text,
    email                  text,
    max_gate               text,
    roles                  text[],
    allowed_source_systems text[],
    site_scope             text[],
    is_demo                boolean,
    active                 boolean,
    tenant_status          text,
    expires_at             timestamptz,
    issued_at              timestamptz,
    auth_method            text
)
LANGUAGE sql
SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
    SELECT s.id,
           a.id,
           a.tenant_id,
           a.kind,
           a.display_name,
           a.email,
           a.max_gate,
           a.roles,
           a.allowed_source_systems,
           a.site_scope,
           a.is_demo OR t.is_demo,
           a.active,
           t.status,
           s.expires_at,
           s.issued_at,
           s.auth_method
      FROM public.sessions s
      JOIN public.actors a ON a.id = s.actor_id AND a.tenant_id = s.tenant_id
      JOIN public.tenants t ON t.id = a.tenant_id
     WHERE s.token_hash = p_token_hash
       AND s.revoked_at IS NULL
       AND a.kind = 'HUMAN';
$$;

CREATE OR REPLACE FUNCTION qms_platform_bootstrap(p_default_tenant_id uuid)
RETURNS TABLE (
    single_tenant boolean,
    tenant_id     uuid,
    company_name  text,
    display_name  text,
    short_name    text,
    subtitle      text,
    logo_badge    text,
    sso_providers jsonb
)
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
DECLARE
    v_tenant_id uuid;
    v_name      text;
    v_count     bigint;
BEGIN
    IF p_default_tenant_id IS NOT NULL THEN
        SELECT t.id, t.name
          INTO v_tenant_id, v_name
          FROM public.tenants t
         WHERE t.id = p_default_tenant_id
           AND t.status = 'ACTIVE';
    ELSE
        SELECT count(*) INTO v_count FROM public.tenants WHERE status = 'ACTIVE';
        IF v_count = 1 THEN
            SELECT t.id, t.name
              INTO v_tenant_id, v_name
              FROM public.tenants t
             WHERE t.status = 'ACTIVE'
             LIMIT 1;
        END IF;
    END IF;

    IF v_tenant_id IS NULL THEN
        RETURN QUERY SELECT false, NULL::uuid, NULL::text, NULL::text, NULL::text, NULL::text, NULL::text, '[]'::jsonb;
        RETURN;
    END IF;

    RETURN QUERY
    SELECT true,
           v_tenant_id,
           v_name,
           b.display_name,
           b.short_name,
           b.subtitle,
           b.logo_badge,
           COALESCE(
               (SELECT jsonb_agg(
                    jsonb_build_object(
                        'provider', p.provider,
                        'display_name', COALESCE(NULLIF(btrim(p.display_name), ''), p.provider)
                    ) ORDER BY p.provider
                )
                FROM public.sso_providers p
                WHERE p.tenant_id = v_tenant_id
                  AND p.enabled = true),
               '[]'::jsonb
           )
      FROM (SELECT 1) AS one
      LEFT JOIN public.tenant_branding b ON b.tenant_id = v_tenant_id;
END;
$$;

CREATE OR REPLACE FUNCTION qms_sso_begin_auth(
    p_default_tenant_id uuid,
    p_company_name      text,
    p_provider          text,
    p_state_hash        text,
    p_nonce             text,
    p_redirect_path     text,
    p_ttl_secs          integer
)
RETURNS TABLE (
    tenant_id    uuid,
    provider     text,
    client_id    text,
    corp_id      text,
    agent_id     text,
    extra_config jsonb
)
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
DECLARE
    v_tenant_id uuid;
    v_count     bigint;
    v_rec       record;
BEGIN
    IF p_company_name IS NOT NULL AND btrim(p_company_name) <> '' THEN
        SELECT t.id INTO v_tenant_id
          FROM public.tenants t
         WHERE btrim(t.name) = btrim(p_company_name)
           AND t.status = 'ACTIVE';
    ELSIF p_default_tenant_id IS NOT NULL THEN
        SELECT t.id INTO v_tenant_id
          FROM public.tenants t
         WHERE t.id = p_default_tenant_id
           AND t.status = 'ACTIVE';
    ELSE
        SELECT count(*) INTO v_count FROM public.tenants WHERE status = 'ACTIVE';
        IF v_count = 1 THEN
            SELECT t.id INTO v_tenant_id FROM public.tenants t WHERE t.status = 'ACTIVE' LIMIT 1;
        END IF;
    END IF;

    IF v_tenant_id IS NULL THEN
        RETURN;
    END IF;

    SELECT p.tenant_id, p.provider, p.client_id, p.corp_id, p.agent_id, p.extra_config
      INTO v_rec
      FROM public.sso_providers p
     WHERE p.tenant_id = v_tenant_id
       AND p.provider = p_provider
       AND p.enabled = true;

    IF NOT FOUND THEN
        RETURN;
    END IF;

    INSERT INTO public.sso_auth_states (
        state_hash, tenant_id, provider, nonce, redirect_path, expires_at
    ) VALUES (
        p_state_hash,
        v_tenant_id,
        p_provider,
        p_nonce,
        COALESCE(NULLIF(p_redirect_path, ''), '/'),
        now() + make_interval(secs => p_ttl_secs)
    );

    RETURN QUERY SELECT v_rec.tenant_id, v_rec.provider, v_rec.client_id, v_rec.corp_id, v_rec.agent_id, v_rec.extra_config;
END;
$$;

CREATE OR REPLACE FUNCTION qms_sso_consume_state(p_state_hash text)
RETURNS TABLE (
    tenant_id           uuid,
    provider            text,
    nonce               text,
    redirect_path       text,
    client_id           text,
    client_secret_enc   bytea,
    client_secret_nonce bytea,
    corp_id             text,
    agent_id            text,
    extra_config        jsonb
)
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
DECLARE
    v_state record;
BEGIN
    UPDATE public.sso_auth_states s
       SET consumed_at = now()
     WHERE s.state_hash = p_state_hash
       AND s.consumed_at IS NULL
       AND s.expires_at > now()
    RETURNING s.tenant_id, s.provider, s.nonce, s.redirect_path
      INTO v_state;

    IF NOT FOUND THEN
        RETURN;
    END IF;

    RETURN QUERY
    SELECT p.tenant_id,
           p.provider,
           v_state.nonce,
           v_state.redirect_path,
           p.client_id,
           p.client_secret_enc,
           p.client_secret_nonce,
           p.corp_id,
           p.agent_id,
           p.extra_config
      FROM public.sso_providers p
      JOIN public.tenants t ON t.id = p.tenant_id
     WHERE p.tenant_id = v_state.tenant_id
       AND p.provider = v_state.provider
       AND p.enabled = true
       AND t.status = 'ACTIVE';
END;
$$;

CREATE OR REPLACE FUNCTION qms_sso_consume_ticket(p_ticket_hash text)
RETURNS TABLE (
    tenant_id uuid,
    actor_id  uuid,
    provider  text
)
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
DECLARE
    v_ticket record;
BEGIN
    UPDATE public.sso_exchange_tickets k
       SET consumed_at = now()
     WHERE k.ticket_hash = p_ticket_hash
       AND k.consumed_at IS NULL
       AND k.expires_at > now()
    RETURNING k.tenant_id, k.actor_id, k.provider
      INTO v_ticket;

    IF NOT FOUND THEN
        RETURN;
    END IF;

    RETURN QUERY
    SELECT v_ticket.tenant_id, v_ticket.actor_id, v_ticket.provider
      FROM public.tenants t
     WHERE t.id = v_ticket.tenant_id
       AND t.status = 'ACTIVE';
END;
$$;

-- ---------------------------------------------------------- permissions --

REVOKE ALL ON FUNCTION qms_login_lookup(text, text) FROM PUBLIC;
REVOKE ALL ON FUNCTION qms_session_resolve(text) FROM PUBLIC;
REVOKE ALL ON FUNCTION qms_platform_bootstrap(uuid) FROM PUBLIC;
REVOKE ALL ON FUNCTION qms_sso_begin_auth(uuid, text, text, text, text, text, integer) FROM PUBLIC;
REVOKE ALL ON FUNCTION qms_sso_consume_state(text) FROM PUBLIC;
REVOKE ALL ON FUNCTION qms_sso_consume_ticket(text) FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'qms_app') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE
            tenant_branding,
            sites,
            sso_providers,
            actor_external_identities,
            sso_auth_states,
            sso_exchange_tickets
        TO qms_app;

        GRANT EXECUTE ON FUNCTION qms_login_lookup(text, text) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_session_resolve(text) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_platform_bootstrap(uuid) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_sso_begin_auth(uuid, text, text, text, text, text, integer) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_sso_consume_state(text) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_sso_consume_ticket(text) TO qms_app;
    END IF;
END $$;
