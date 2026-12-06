-- Final plan section 5 and acceptance gate 4: an actor may be scoped to a set of
-- sites, and a scoped actor may never read, write or export another site's
-- records. The tenant boundary is unchanged; the site boundary narrows it.
--
-- An empty scope means the actor covers the whole tenant, so an unconfigured
-- deployment behaves exactly as before. The scope is set per transaction by
-- the service from the authenticated server-side context only.

ALTER TABLE actors ADD COLUMN IF NOT EXISTS site_scope text[] NOT NULL DEFAULT '{}';

CREATE OR REPLACE FUNCTION qms_site_allowed(site text) RETURNS boolean
LANGUAGE sql
STABLE
AS $$
    SELECT CASE
        WHEN NULLIF(current_setting('app.allowed_sites', true), '') IS NULL THEN true
        ELSE site = ANY (string_to_array(current_setting('app.allowed_sites', true), ','))
    END;
$$;

-- The tables that carry a site of their own.
DROP POLICY IF EXISTS source_records_tenant_isolation ON source_records;
CREATE POLICY source_records_tenant_isolation ON source_records
    USING (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id))
    WITH CHECK (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id));

DROP POLICY IF EXISTS quality_events_tenant_isolation ON quality_events;
CREATE POLICY quality_events_tenant_isolation ON quality_events
    USING (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id))
    WITH CHECK (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id));

DROP POLICY IF EXISTS genealogy_lots_tenant_isolation ON genealogy_lots;
CREATE POLICY genealogy_lots_tenant_isolation ON genealogy_lots
    USING (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id))
    WITH CHECK (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id));

DROP POLICY IF EXISTS genealogy_edges_tenant_isolation ON genealogy_edges;
CREATE POLICY genealogy_edges_tenant_isolation ON genealogy_edges
    USING (tenant_id = qms_current_tenant()
           AND qms_site_allowed(from_site_id) AND qms_site_allowed(to_site_id))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND qms_site_allowed(from_site_id) AND qms_site_allowed(to_site_id));

-- The tables that inherit their site from a parent record. The parent is itself
-- protected by row level security, so an invisible parent hides its children.
DROP POLICY IF EXISTS source_record_versions_tenant_isolation ON source_record_versions;
CREATE POLICY source_record_versions_tenant_isolation ON source_record_versions
    USING (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM source_records r
                        WHERE r.id = source_record_versions.source_record_id
                          AND r.tenant_id = source_record_versions.tenant_id))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM source_records r
                        WHERE r.id = source_record_versions.source_record_id
                          AND r.tenant_id = source_record_versions.tenant_id));

DROP POLICY IF EXISTS quality_event_source_links_tenant_isolation ON quality_event_source_links;
CREATE POLICY quality_event_source_links_tenant_isolation ON quality_event_source_links
    USING (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM quality_events e
                        WHERE e.id = quality_event_source_links.event_id
                          AND e.tenant_id = quality_event_source_links.tenant_id))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM quality_events e
                        WHERE e.id = quality_event_source_links.event_id
                          AND e.tenant_id = quality_event_source_links.tenant_id));

DROP POLICY IF EXISTS event_revisions_tenant_isolation ON event_revisions;
CREATE POLICY event_revisions_tenant_isolation ON event_revisions
    USING (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM quality_events e
                        WHERE e.id = event_revisions.event_id
                          AND e.tenant_id = event_revisions.tenant_id))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM quality_events e
                        WHERE e.id = event_revisions.event_id
                          AND e.tenant_id = event_revisions.tenant_id));

DROP POLICY IF EXISTS containment_actions_tenant_isolation ON containment_actions;
CREATE POLICY containment_actions_tenant_isolation ON containment_actions
    USING (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM quality_events e
                        WHERE e.id = containment_actions.event_id
                          AND e.tenant_id = containment_actions.tenant_id))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM quality_events e
                        WHERE e.id = containment_actions.event_id
                          AND e.tenant_id = containment_actions.tenant_id));

DROP POLICY IF EXISTS containment_acks_tenant_isolation ON containment_acks;
CREATE POLICY containment_acks_tenant_isolation ON containment_acks
    USING (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM containment_actions a
                        WHERE a.id = containment_acks.action_id
                          AND a.tenant_id = containment_acks.tenant_id))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND EXISTS (SELECT 1 FROM containment_actions a
                        WHERE a.id = containment_acks.action_id
                          AND a.tenant_id = containment_acks.tenant_id));

-- A CAPA without an event is a tenant-level record and stays visible.
DROP POLICY IF EXISTS capas_tenant_isolation ON capas;
CREATE POLICY capas_tenant_isolation ON capas
    USING (tenant_id = qms_current_tenant()
           AND (event_id IS NULL
                OR EXISTS (SELECT 1 FROM quality_events e
                            WHERE e.id = capas.event_id
                              AND e.tenant_id = capas.tenant_id)))
    WITH CHECK (tenant_id = qms_current_tenant()
           AND (event_id IS NULL
                OR EXISTS (SELECT 1 FROM quality_events e
                            WHERE e.id = capas.event_id
                              AND e.tenant_id = capas.tenant_id)));

-- The auth lookups must carry the scope so the service can pin it per request.
DROP FUNCTION IF EXISTS qms_login_lookup(text);
CREATE FUNCTION qms_login_lookup(p_email text)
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
           a.site_scope,
           a.is_demo,
           a.active,
           c.password_hash
      FROM actors a
      JOIN auth_credentials c ON c.actor_id = a.id AND c.tenant_id = a.tenant_id
     WHERE a.email = p_email
     ORDER BY a.created_at
     LIMIT 1;
$$;

DROP FUNCTION IF EXISTS qms_session_resolve(text);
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
           a.site_scope,
           a.is_demo,
           a.active,
           s.expires_at
      FROM sessions s
      JOIN actors a ON a.id = s.actor_id AND a.tenant_id = s.tenant_id
     WHERE s.token_hash = p_token_hash
       AND s.revoked_at IS NULL;
$$;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'qms_app') THEN
        GRANT EXECUTE ON FUNCTION qms_site_allowed(text) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_login_lookup(text) TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_session_resolve(text) TO qms_app;
    END IF;
END $$;
