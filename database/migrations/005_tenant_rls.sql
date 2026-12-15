BEGIN;

-- Ensure works and royalty_status tables exist with tenant ownership before enforcing RLS.
CREATE TABLE IF NOT EXISTS works (
    uuid UUID PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    blake3_hash CHAR(64) NOT NULL UNIQUE CHECK (blake3_hash ~ '^[0-9a-f]{64}$'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

ALTER TABLE works
    ADD COLUMN IF NOT EXISTS tenant_id TEXT NOT NULL DEFAULT '';

CREATE INDEX IF NOT EXISTS works_tenant_uuid_idx
    ON works (tenant_id, uuid);

CREATE INDEX IF NOT EXISTS works_tenant_blake3_idx
    ON works (tenant_id, blake3_hash);

CREATE TABLE IF NOT EXISTS royalty_status (
    work_uuid UUID PRIMARY KEY REFERENCES works(uuid) ON DELETE RESTRICT,
    state TEXT NOT NULL CHECK (state IN ('unknown', 'registered', 'claimable', 'settled', 'disputed', 'frozen')),
    split JSONB,
    currency TEXT,
    source TEXT NOT NULL DEFAULT 'indexer',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Fail-closed PostgreSQL Row-Level Security (RLS) scoped to app.current_tenant_id.
-- When app.current_tenant_id is unset or empty, NULLIF(..., '') yields NULL and
-- equality checks evaluate to FALSE, blocking all cross-tenant reads and writes.
ALTER TABLE works ENABLE ROW LEVEL SECURITY;
ALTER TABLE works FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS works_tenant_isolation ON works;
CREATE POLICY works_tenant_isolation ON works
    USING (tenant_id = NULLIF(current_setting('app.current_tenant_id', true), ''))
    WITH CHECK (tenant_id = NULLIF(current_setting('app.current_tenant_id', true), ''));

ALTER TABLE royalty_status ENABLE ROW LEVEL SECURITY;
ALTER TABLE royalty_status FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS royalty_status_tenant_isolation ON royalty_status;
CREATE POLICY royalty_status_tenant_isolation ON royalty_status
    USING (
        EXISTS (
            SELECT 1
            FROM works w
            WHERE w.uuid = royalty_status.work_uuid
              AND w.tenant_id = NULLIF(current_setting('app.current_tenant_id', true), '')
        )
    )
    WITH CHECK (
        EXISTS (
            SELECT 1
            FROM works w
            WHERE w.uuid = royalty_status.work_uuid
              AND w.tenant_id = NULLIF(current_setting('app.current_tenant_id', true), '')
        )
    );

-- Enforce tenant isolation on usage_events while preserving append-only triggers
-- (usage_events_reject_update and usage_events_reject_delete from 003_phase_a_metering.sql).
ALTER TABLE usage_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE usage_events FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS usage_events_tenant_isolation ON usage_events;
CREATE POLICY usage_events_tenant_isolation ON usage_events
    USING (tenant_id = NULLIF(current_setting('app.current_tenant_id', true), ''))
    WITH CHECK (tenant_id = NULLIF(current_setting('app.current_tenant_id', true), ''));

COMMIT;
