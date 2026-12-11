-- Resolve credentials only from an unambiguous enterprise name or stored hash.
-- Existing tenant data is never rewritten: invalid/ambiguous names fail migration.

ALTER TABLE tenants
    ADD CONSTRAINT tenants_name_nonblank CHECK (btrim(name) <> '');
CREATE UNIQUE INDEX tenants_trimmed_name_unique ON tenants (btrim(name));

ALTER TABLE actors ADD CONSTRAINT actors_tenant_id_id_unique UNIQUE (tenant_id, id);

CREATE TABLE machine_credentials (
    tenant_id  uuid        NOT NULL REFERENCES tenants (id),
    id         uuid        PRIMARY KEY,
    actor_id   uuid        NOT NULL,
    token_hash text        NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, actor_id) REFERENCES actors (tenant_id, id)
);

ALTER TABLE machine_credentials ENABLE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON machine_credentials
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

-- Remove the unsafe global-email overload rather than retaining a fallback.
DROP FUNCTION qms_login_lookup(text);
CREATE FUNCTION qms_login_lookup(p_company_name text, p_email text)
RETURNS TABLE (
    actor_id               uuid,
    tenant_id              uuid,
    kind                   text,
    display_name           text,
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
       AND a.email = p_email
       AND a.kind = 'HUMAN';
$$;

DROP FUNCTION qms_session_resolve(text);
CREATE FUNCTION qms_session_resolve(p_token_hash text)
RETURNS TABLE (
    session_id             uuid,
    actor_id               uuid,
    tenant_id              uuid,
    kind                   text,
    display_name           text,
    max_gate               text,
    roles                  text[],
    allowed_source_systems text[],
    site_scope             text[],
    is_demo                boolean,
    active                 boolean,
    tenant_status          text,
    expires_at             timestamptz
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
           a.max_gate,
           a.roles,
           a.allowed_source_systems,
           a.site_scope,
           a.is_demo OR t.is_demo,
           a.active,
           t.status,
           s.expires_at
      FROM public.sessions s
      JOIN public.actors a ON a.id = s.actor_id AND a.tenant_id = s.tenant_id
      JOIN public.tenants t ON t.id = a.tenant_id
     WHERE s.token_hash = p_token_hash
       AND s.revoked_at IS NULL
       AND a.kind = 'HUMAN';
$$;

CREATE FUNCTION qms_machine_resolve(p_token_hash text)
RETURNS TABLE (
    actor_id               uuid,
    tenant_id              uuid,
    kind                   text,
    display_name           text,
    max_gate               text,
    roles                  text[],
    allowed_source_systems text[],
    site_scope             text[],
    is_demo                boolean,
    active                 boolean,
    tenant_status          text
)
LANGUAGE sql
SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
    SELECT a.id,
           a.tenant_id,
           a.kind,
           a.display_name,
           a.max_gate,
           a.roles,
           a.allowed_source_systems,
           a.site_scope,
           a.is_demo OR t.is_demo,
           a.active,
           t.status
      FROM public.machine_credentials m
      JOIN public.actors a ON a.id = m.actor_id AND a.tenant_id = m.tenant_id
      JOIN public.tenants t ON t.id = a.tenant_id
     WHERE m.token_hash = p_token_hash
       AND m.revoked_at IS NULL
       AND m.expires_at > now()
       AND a.kind IN ('AGENT', 'SYSTEM');
$$;

REVOKE ALL ON FUNCTION qms_login_lookup(text, text) FROM PUBLIC;
REVOKE ALL ON FUNCTION qms_session_resolve(text) FROM PUBLIC;
REVOKE ALL ON FUNCTION qms_machine_resolve(text) FROM PUBLIC;
REVOKE ALL ON TABLE machine_credentials FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'qms_app') THEN
        REVOKE ALL ON TABLE machine_credentials FROM qms_app;
        GRANT SELECT ON TABLE machine_credentials TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_login_lookup(text, text) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_session_resolve(text) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_machine_resolve(text) TO qms_app;
    END IF;
END $$;
