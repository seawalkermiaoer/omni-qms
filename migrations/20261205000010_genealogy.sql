-- Final plan section 7.2: batch genealogy.
--
-- A lot is identified by its plant and its lot number together, so the same lot
-- number at two plants can never be silently merged. Edges record charging,
-- splitting and mixing. Both tables are append-only facts of the tenant; the
-- platform never writes to a source system database.

CREATE TABLE IF NOT EXISTS genealogy_lots (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    site_id              text        NOT NULL,
    lot_ref              text        NOT NULL,
    lot_kind             text        NOT NULL
        CHECK (lot_kind IN ('RAW', 'INTERMEDIATE', 'FINISHED')),
    supplier_lot_ref     text,
    expiry_at            timestamptz,
    source_system        text        NOT NULL,
    recorded_by_actor_id uuid        NOT NULL,
    created_at           timestamptz NOT NULL DEFAULT now()
);

-- One lot per plant; the same lot number at another plant is another lot.
CREATE UNIQUE INDEX IF NOT EXISTS genealogy_lots_identity_idx
    ON genealogy_lots (tenant_id, site_id, lot_ref);

CREATE TABLE IF NOT EXISTS genealogy_edges (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    from_site_id         text        NOT NULL,
    from_lot_ref         text        NOT NULL,
    to_site_id           text        NOT NULL,
    to_lot_ref           text        NOT NULL,
    edge_kind            text        NOT NULL
        CHECK (edge_kind IN ('CONSUMPTION', 'SPLIT', 'MIX')),
    quantity             double precision NOT NULL CHECK (quantity > 0),
    unit                 text        NOT NULL,
    occurred_at          timestamptz NOT NULL,
    source_system        text        NOT NULL,
    recorded_by_actor_id uuid        NOT NULL,
    created_at           timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS genealogy_edges_from_idx
    ON genealogy_edges (tenant_id, from_site_id, from_lot_ref);

CREATE INDEX IF NOT EXISTS genealogy_edges_to_idx
    ON genealogy_edges (tenant_id, to_site_id, to_lot_ref);

ALTER TABLE genealogy_lots ENABLE ROW LEVEL SECURITY;
CREATE POLICY genealogy_lots_tenant_isolation ON genealogy_lots
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

ALTER TABLE genealogy_edges ENABLE ROW LEVEL SECURITY;
CREATE POLICY genealogy_edges_tenant_isolation ON genealogy_edges
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT, UPDATE, DELETE ON genealogy_lots TO qms_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON genealogy_edges TO qms_app;
