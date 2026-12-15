BEGIN;

CREATE TABLE IF NOT EXISTS works (
    uuid UUID PRIMARY KEY,
    blake3_hash CHAR(64) NOT NULL UNIQUE CHECK (blake3_hash ~ '^[0-9a-f]{64}$'),
    tenant_id TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

ALTER TABLE works
    ADD COLUMN IF NOT EXISTS tenant_id TEXT NOT NULL DEFAULT '';

CREATE INDEX IF NOT EXISTS works_tenant_id_idx
    ON works (tenant_id);

CREATE TABLE IF NOT EXISTS royalty_status (
    work_uuid UUID PRIMARY KEY REFERENCES works(uuid) ON DELETE RESTRICT,
    state TEXT NOT NULL CHECK (
        state IN ('unknown', 'registered', 'claimable', 'settled', 'disputed', 'frozen', 'pending')
    ),
    split JSONB,
    currency TEXT,
    source TEXT NOT NULL DEFAULT 'indexer',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

COMMIT;
