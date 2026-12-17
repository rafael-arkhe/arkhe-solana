-- Partial B-tree indexes for usage_events evidence digest lookups.
-- Mirrored from database/migrations/009_usage_events_evidence_indexes.sql.
-- Note: For large live databases, operators may run the CREATE INDEX CONCURRENTLY
-- equivalents outside a transaction block to avoid write locks.

CREATE INDEX IF NOT EXISTS usage_events_tenant_evidence_hash_idx
    ON usage_events (tenant_id, evidence_hash)
    WHERE evidence_hash IS NOT NULL;

CREATE INDEX IF NOT EXISTS usage_events_tenant_runtime_evidence_digest_idx
    ON usage_events (tenant_id, (metadata->>'runtime_evidence_digest'))
    WHERE (metadata->>'runtime_evidence_digest') IS NOT NULL;

CREATE INDEX IF NOT EXISTS usage_events_evidence_hash_started_at_idx
    ON usage_events (evidence_hash, started_at DESC)
    WHERE evidence_hash IS NOT NULL;
