BEGIN;

CREATE TABLE IF NOT EXISTS cctp_settlement_nonces (
    deterministic_nonce TEXT PRIMARY KEY,
    status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled')),
    work_id TEXT,
    provenance_hash TEXT,
    source_domain INTEGER,
    destination_domain INTEGER,
    cctp_nonce BIGINT,
    source_tx_hash TEXT,
    message_hash TEXT,
    attestation_hex TEXT,
    solana_tx_signature TEXT,
    amount_minor_units BIGINT,
    settled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS cctp_settlement_nonces_status_idx
    ON cctp_settlement_nonces (status);

COMMIT;
