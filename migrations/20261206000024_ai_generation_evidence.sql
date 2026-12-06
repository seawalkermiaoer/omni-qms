-- Final plan section 5: an agent generation keeps its input, the model and
-- prompt versions it ran with and the retrieved slices it was given, so an
-- audit can replay what was actually used. The output itself is the drafted
-- record, which keeps its own version and audit chain.

CREATE TABLE IF NOT EXISTS ai_generations (
    id             uuid        PRIMARY KEY,
    tenant_id      uuid        NOT NULL REFERENCES tenants (id),
    event_id       uuid        NOT NULL REFERENCES quality_events (id),
    actor_id       uuid        NOT NULL,
    actor_kind     text        NOT NULL CHECK (actor_kind IN ('HUMAN', 'AGENT', 'SYSTEM')),
    model          text        NOT NULL CHECK (length(btrim(model)) > 0),
    prompt_version text        NOT NULL CHECK (length(btrim(prompt_version)) > 0),
    input          text        NOT NULL CHECK (length(btrim(input)) > 0),
    rag_slices     jsonb       NOT NULL DEFAULT '[]'::jsonb,
    created_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, event_id)
);

ALTER TABLE ai_generations ENABLE ROW LEVEL SECURITY;
CREATE POLICY ai_generations_tenant_isolation ON ai_generations
    USING (tenant_id = qms_current_tenant())
    WITH CHECK (tenant_id = qms_current_tenant());

GRANT SELECT, INSERT ON ai_generations TO qms_app;
