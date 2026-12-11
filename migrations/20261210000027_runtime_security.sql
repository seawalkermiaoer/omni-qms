DO $$
DECLARE
    t text;
BEGIN
    FOR t IN
        SELECT c.relname
          FROM pg_class c
          JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = 'public' AND c.relkind = 'r'
           AND c.relname NOT IN ('_sqlx_migrations', 'object_contracts')
    LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    END LOOP;
END $$;

CREATE FUNCTION qms_tenant_is_active() RETURNS boolean
LANGUAGE sql VOLATILE SECURITY DEFINER
SET search_path = pg_catalog, public, pg_temp
AS $$
    SELECT COALESCE((
        SELECT status = 'ACTIVE' FROM public.tenants
         WHERE id = public.qms_current_tenant()
         FOR SHARE
    ), false);
$$;
REVOKE ALL ON FUNCTION qms_tenant_is_active() FROM PUBLIC;

DROP POLICY object_contracts_read ON object_contracts;
CREATE POLICY object_contracts_read ON object_contracts FOR SELECT USING (true);

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'qms_app') THEN
        REVOKE INSERT, UPDATE, DELETE, TRUNCATE, REFERENCES, TRIGGER ON object_contracts FROM qms_app;
        REVOKE INSERT, UPDATE, DELETE, TRUNCATE, REFERENCES, TRIGGER ON tenants FROM qms_app;
        GRANT SELECT ON object_contracts, tenants TO qms_app;
        GRANT EXECUTE ON FUNCTION qms_tenant_is_active() TO qms_app;
    END IF;
END $$;
