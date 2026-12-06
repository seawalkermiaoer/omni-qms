-- Final plan section 3.2: unified lot semantics.
--
-- A lot is identified by its plant, the source system that owns it and the
-- primary key that system uses for the lot. The batch number stays a label, so
-- the same number at two plants, in two source systems or under two primary
-- keys never merges two physical lots. Material and material version are
-- explicit; a lot that was registered before this rule carries no material and
-- is reported as a blocker until it is registered again with one.

ALTER TABLE genealogy_lots ADD COLUMN IF NOT EXISTS lot_key text;
ALTER TABLE genealogy_lots ADD COLUMN IF NOT EXISTS material_ref text;
ALTER TABLE genealogy_lots ADD COLUMN IF NOT EXISTS material_version text;

-- The previous identity was the batch number, so it becomes the lot key.
UPDATE genealogy_lots SET lot_key = lot_ref WHERE lot_key IS NULL;

ALTER TABLE genealogy_lots ALTER COLUMN lot_key SET NOT NULL;

DROP INDEX IF EXISTS genealogy_lots_identity_idx;

CREATE UNIQUE INDEX IF NOT EXISTS genealogy_lots_identity_idx
    ON genealogy_lots (tenant_id, site_id, source_system, lot_key);

ALTER TABLE genealogy_edges ADD COLUMN IF NOT EXISTS from_source_system text;
ALTER TABLE genealogy_edges ADD COLUMN IF NOT EXISTS from_lot_key text;
ALTER TABLE genealogy_edges ADD COLUMN IF NOT EXISTS to_source_system text;
ALTER TABLE genealogy_edges ADD COLUMN IF NOT EXISTS to_lot_key text;

UPDATE genealogy_edges
   SET from_source_system = source_system, from_lot_key = from_lot_ref
 WHERE from_lot_key IS NULL;

UPDATE genealogy_edges
   SET to_source_system = source_system, to_lot_key = to_lot_ref
 WHERE to_lot_key IS NULL;

ALTER TABLE genealogy_edges ALTER COLUMN from_source_system SET NOT NULL;
ALTER TABLE genealogy_edges ALTER COLUMN from_lot_key SET NOT NULL;
ALTER TABLE genealogy_edges ALTER COLUMN to_source_system SET NOT NULL;
ALTER TABLE genealogy_edges ALTER COLUMN to_lot_key SET NOT NULL;

DROP INDEX IF EXISTS genealogy_edges_from_idx;
DROP INDEX IF EXISTS genealogy_edges_to_idx;

-- The batch number is no longer part of an edge's identity, so the columns that
-- used to carry it are dropped once their lot keys are in place.
ALTER TABLE genealogy_edges DROP COLUMN IF EXISTS from_lot_ref;
ALTER TABLE genealogy_edges DROP COLUMN IF EXISTS to_lot_ref;

CREATE INDEX IF NOT EXISTS genealogy_edges_from_idx
    ON genealogy_edges (tenant_id, from_site_id, from_source_system, from_lot_key);

CREATE INDEX IF NOT EXISTS genealogy_edges_to_idx
    ON genealogy_edges (tenant_id, to_site_id, to_source_system, to_lot_key);
