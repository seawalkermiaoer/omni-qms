-- Final plan sections 5, 8 and 12: evidence attachments.
--
-- The bytes live in a content-addressed object store; this table records what
-- was captured, for which object, by whom and under which SM3 digest. Rows are
-- append-only: captured evidence is never edited and never deleted.

CREATE TABLE IF NOT EXISTS attachments (
    id                   uuid PRIMARY KEY,
    tenant_id            uuid        NOT NULL REFERENCES tenants (id),
    object_type          text        NOT NULL
        CHECK (object_type IN ('SOURCE_RECORD', 'QUALITY_EVENT', 'CONTAINMENT_ACTION',
                               'RECALL', 'OBJECT_RECORD')),
    object_id            uuid        NOT NULL,
    kind                 text        NOT NULL
        CHECK (kind IN ('IMAGE', 'VIDEO', 'DOCUMENT', 'OTHER')),
    file_name            text        NOT NULL,
    content_type         text        NOT NULL,
    size_bytes           bigint      NOT NULL CHECK (size_bytes > 0),
    content_hash         text        NOT NULL CHECK (length(content_hash) = 64),
    captured_by_actor_id uuid        NOT NULL,
    captured_at          timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS attachments_object_idx
    ON attachments (tenant_id, object_type, object_id);

CREATE TRIGGER trg_attachments_append_only
    BEFORE UPDATE OR DELETE ON attachments
    FOR EACH ROW EXECUTE FUNCTION qms_append_only();

ALTER TABLE attachments ENABLE ROW LEVEL SECURITY;
CREATE POLICY attachments_tenant_isolation ON attachments
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT ON attachments TO qms_app;
