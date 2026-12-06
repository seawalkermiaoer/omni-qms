-- Final plan section 7.1: a qualification finding names the person it is about
-- so that the finding can block that person's approvals.
ALTER TABLE quality_events
    ADD COLUMN IF NOT EXISTS subject_ref text,
    ADD COLUMN IF NOT EXISTS subject_actor_id uuid REFERENCES actors (id);

CREATE INDEX IF NOT EXISTS quality_events_subject_actor_idx
    ON quality_events (tenant_id, subject_actor_id);
