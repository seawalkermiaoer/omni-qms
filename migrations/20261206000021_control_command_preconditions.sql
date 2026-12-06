-- Final plan section 3 item 9: what a control command must carry.
--
-- A command names the target it acts on together with the version of that
-- target the decision was taken against, and records the authorization basis it
-- was issued under. A receipt states the version the source actually acted on,
-- so a target that moved on is refused instead of being silently isolated. A
-- command that passed its deadline is never delivered afterwards, so the outbox
-- records when that happened.

ALTER TABLE containment_actions
    ADD COLUMN IF NOT EXISTS target_version text,
    ADD COLUMN IF NOT EXISTS authorization_basis jsonb;

ALTER TABLE containment_acks
    ADD COLUMN IF NOT EXISTS target_version text;

ALTER TABLE outbox_messages
    ADD COLUMN IF NOT EXISTS expired_at timestamptz;
