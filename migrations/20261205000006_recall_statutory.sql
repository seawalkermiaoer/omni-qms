ALTER TABLE recalls
    ADD COLUMN IF NOT EXISTS risk_known_at            timestamptz,
    ADD COLUMN IF NOT EXISTS plan_reported_at         timestamptz,
    ADD COLUMN IF NOT EXISTS completed_at             timestamptz,
    ADD COLUMN IF NOT EXISTS summary_reported_at      timestamptz,
    ADD COLUMN IF NOT EXISTS last_progress_report_at  timestamptz,
    ADD COLUMN IF NOT EXISTS progress_report_exempt   boolean     NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS extension_regulator_ref  text,
    ADD COLUMN IF NOT EXISTS extension_until          timestamptz,
    ADD COLUMN IF NOT EXISTS sold_to_consumers        boolean,
    ADD COLUMN IF NOT EXISTS notification_sufficient  boolean,
    ADD COLUMN IF NOT EXISTS notification_failed_at   timestamptz;
