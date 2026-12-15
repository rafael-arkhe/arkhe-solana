use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use rust_decimal::Decimal;
use sqlx::{PgPool, Row};
use std::time::Duration;
use uuid::Uuid;

async fn temporary_postgres() -> anyhow::Result<(PostgreSQL, PgPool)> {
    let settings = SettingsBuilder::new()
        .version(VersionReq::parse("=16.4.0")?)
        .host("127.0.0.1")
        .port(0)
        .username("postgres")
        .password("arkhe-test")
        .timeout(Some(Duration::from_secs(60)))
        .temporary(true)
        .build();

    let mut postgres = PostgreSQL::new(settings);
    postgres.setup().await?;
    postgres.start().await?;
    postgres.create_database("arkhe_test").await?;

    let database_url = postgres.settings().url("arkhe_test");
    let pool = PgPool::connect(&database_url).await?;

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/003_phase_a_metering.sql"
    ))
    .execute(&pool)
    .await?;

    Ok((postgres, pool))
}

async fn insert_usage(pool: &PgPool, idempotency_key: &str) -> anyhow::Result<Uuid> {
    let request_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO usage_events (
            request_id, idempotency_key, request_digest, tenant_id,
            tool, tool_version, price_book_version, pricing_rule_id,
            started_at, duration_ms, bytes_in, bytes_out,
            execution_status, domain_outcome, verification_level,
            estimated_cost_usd, billable_units, billable_amount_usd,
            evidence_hash, metadata
        ) VALUES (
            $1,$2,$3,$4,$5,$6,$7,$8,
            NOW(),10,100,200,$9,$10,$11,
            NULL,1,$12,$13,$14
        )
        "#,
    )
    .bind(request_id)
    .bind(idempotency_key)
    .bind("a".repeat(64))
    .bind("tenant-a")
    .bind("verify_provenance")
    .bind("0.2.1")
    .bind("phase-a-free-v1")
    .bind("phase-a-free-verify")
    .bind("completed")
    .bind("PASS")
    .bind("release")
    .bind(Decimal::ZERO)
    .bind("b".repeat(64))
    .bind(serde_json::json!({"phase":"A"}))
    .execute(pool)
    .await?;
    Ok(request_id)
}

#[tokio::test]
async fn usage_events_are_append_only_and_idempotent() -> anyhow::Result<()> {
    let (postgres, pool) = temporary_postgres().await?;

    let request_id = insert_usage(&pool, "idem-001").await?;

    let count: i64 =
        sqlx::query("SELECT COUNT(*) AS count FROM usage_events WHERE request_id = $1")
            .bind(request_id)
            .fetch_one(&pool)
            .await?
            .get("count");
    assert_eq!(count, 1);

    let update = sqlx::query("UPDATE usage_events SET duration_ms = 999 WHERE request_id = $1")
        .bind(request_id)
        .execute(&pool)
        .await;
    assert!(update.is_err(), "UPDATE unexpectedly succeeded");

    let delete = sqlx::query("DELETE FROM usage_events WHERE request_id = $1")
        .bind(request_id)
        .execute(&pool)
        .await;
    assert!(delete.is_err(), "DELETE unexpectedly succeeded");

    let duplicate = insert_usage(&pool, "idem-001").await;
    assert!(
        duplicate.is_err(),
        "duplicate idempotency unexpectedly succeeded"
    );

    pool.close().await;
    postgres.stop().await?;
    Ok(())
}

#[tokio::test]
async fn rls_and_royalty_store_block_cross_tenant_reads_and_billing_spoofing() -> anyhow::Result<()>
{
    use arkhe_provenance_mcp::metering::{UsageEvent, UsageLedger, UsageLedgerPort};
    use arkhe_provenance_mcp::royalty::RoyaltyStore;
    use arkhe_provenance_mcp::settlement::{
        BridgeSettlementDispatcher, CrossChainReceipt, SettlementProtocol,
    };
    use chrono::Utc;
    use std::sync::Arc;

    let (postgres, admin_pool) = temporary_postgres().await?;

    // Apply RLS migration on top of 003_phase_a_metering.sql.
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/004_tenant_rls.sql"
    ))
    .execute(&admin_pool)
    .await?;

    // Create a non-superuser application role so PostgreSQL RLS policies are enforced.
    sqlx::raw_sql(
        r#"
        DO $$
        BEGIN
            IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'arkhe_app') THEN
                CREATE ROLE arkhe_app LOGIN PASSWORD 'arkhe-app-pass' NOSUPERUSER NOCREATEDB NOCREATEROLE;
            END IF;
        END $$;
        GRANT SELECT, INSERT ON works, royalty_status, usage_events TO arkhe_app;
        "#,
    )
    .execute(&admin_pool)
    .await?;

    let work_a_uuid = Uuid::new_v4();
    let work_a_hash = "a".repeat(64);
    sqlx::query("INSERT INTO works (uuid, tenant_id, blake3_hash) VALUES ($1, $2, $3)")
        .bind(work_a_uuid)
        .bind("tenant-a")
        .bind(&work_a_hash)
        .execute(&admin_pool)
        .await?;
    sqlx::query(
        "INSERT INTO royalty_status (work_uuid, state, currency, source) VALUES ($1, 'settled', 'USDC', 'indexer')",
    )
    .bind(work_a_uuid)
    .execute(&admin_pool)
    .await?;

    // Seed an external bridge receipt for tenant-a's work to ensure tenant-b cannot leak it.
    let dispatcher = Arc::new(BridgeSettlementDispatcher::new());
    dispatcher
        .record_external_receipt(CrossChainReceipt {
            receipt_id: "cctp-tenant-a".into(),
            work_id: work_a_uuid.to_string(),
            protocol: SettlementProtocol::CircleCctp,
            status: "settled".into(),
            amount_minor_units: 1_000_000,
            currency: "USDC".into(),
            solana_tx_signature: "sol_sig_tenant_a".into(),
            source_tx_hash: Some("0x123".into()),
            recorded_at: Utc::now(),
        })
        .await;

    // Connect as non-superuser arkhe_app role.
    let app_url = format!(
        "postgres://arkhe_app:arkhe-app-pass@127.0.0.1:{}/arkhe_test",
        postgres.settings().port
    );
    let app_pool = PgPool::connect(&app_url).await?;

    let store = RoyaltyStore::with_receipt_source(app_pool.clone(), dispatcher);

    // 1. Owning tenant-a can read its work and royalty_status.
    let own = store.get(&work_a_uuid.to_string(), "tenant-a").await?;
    assert!(own.found);
    assert_eq!(own.work_uuid, Some(work_a_uuid));
    assert_eq!(own.state.as_deref(), Some("settled"));
    assert_eq!(own.bridge_receipts.len(), 1);

    // 2. Cross-tenant read by tenant-b (by UUID and by BLAKE3 hash) must return found=false and 0 receipts.
    let cross_by_uuid = store.get(&work_a_uuid.to_string(), "tenant-b").await?;
    assert!(!cross_by_uuid.found);
    assert!(cross_by_uuid.work_uuid.is_none());
    assert!(cross_by_uuid.bridge_receipts.is_empty());

    let cross_by_hash = store.get(&work_a_hash, "tenant-b").await?;
    assert!(!cross_by_hash.found);
    assert!(cross_by_hash.work_uuid.is_none());

    // 3. Direct SQL under RLS with app.current_tenant_id = 'tenant-b' sees 0 rows in works & royalty_status.
    let mut tx = app_pool.begin().await?;
    sqlx::query("SELECT set_config('app.current_tenant_id', 'tenant-b', true)")
        .execute(&mut *tx)
        .await?;
    let visible_works: i64 = sqlx::query("SELECT COUNT(*) AS c FROM works")
        .fetch_one(&mut *tx)
        .await?
        .get("c");
    let visible_royalties: i64 = sqlx::query("SELECT COUNT(*) AS c FROM royalty_status")
        .fetch_one(&mut *tx)
        .await?
        .get("c");
    assert_eq!(visible_works, 0);
    assert_eq!(visible_royalties, 0);

    // 4. Attempting to INSERT a usage_event for tenant-a while session is scoped to tenant-b is blocked by RLS.
    let spoofed_insert = sqlx::query(
        r#"
        INSERT INTO usage_events (
            request_id, idempotency_key, request_digest, tenant_id,
            tool, tool_version, price_book_version, pricing_rule_id,
            started_at, duration_ms, bytes_in, bytes_out,
            execution_status, domain_outcome, verification_level,
            estimated_cost_usd, billable_units, billable_amount_usd,
            evidence_hash, metadata
        ) VALUES (
            $1, 'spoof-key', $2, 'tenant-a',
            'get_royalty_status', '0.2.1', 'phase-b-settlement-v1', 'rule',
            NOW(), 1, 10, 10, 'completed', 'FOUND', NULL,
            NULL, 1, 0, NULL, '{}'::jsonb
        )
        "#,
    )
    .bind(Uuid::new_v4())
    .bind("c".repeat(64))
    .execute(&mut *tx)
    .await;
    assert!(
        spoofed_insert.is_err(),
        "RLS must reject cross-tenant usage_events INSERT"
    );
    tx.rollback().await?;

    // 5. UsageLedger append + find_idempotency succeed for the owning tenant under RLS,
    //    and append-only triggers still block UPDATE/DELETE.
    let ledger = UsageLedger::new(app_pool.clone());
    let req_id = Uuid::new_v4();
    ledger
        .append(UsageEvent {
            request_id: req_id,
            idempotency_key: "rls-idem-1".into(),
            request_digest: "d".repeat(64),
            tenant_id: "tenant-a".into(),
            tool: "get_royalty_status".into(),
            tool_version: "0.2.1".into(),
            price_book_version: "phase-b-settlement-v1".into(),
            pricing_rule_id: "royalty-status-reconciled".into(),
            started_at: Utc::now(),
            duration_ms: 5,
            bytes_in: 42,
            bytes_out: 64,
            execution_status: "completed".into(),
            domain_outcome: "FOUND".into(),
            verification_level: None,
            estimated_cost_usd: None,
            billable_units: 1,
            billable_amount_usd: Decimal::ZERO,
            evidence_hash: None,
            metadata: serde_json::json!({}),
        })
        .await?;

    assert!(ledger
        .find_idempotency("tenant-a", "rls-idem-1")
        .await?
        .is_some());
    assert!(ledger
        .find_idempotency("tenant-b", "rls-idem-1")
        .await?
        .is_none());

    let update_err = sqlx::query("UPDATE usage_events SET duration_ms = 123 WHERE request_id = $1")
        .bind(req_id)
        .execute(&admin_pool)
        .await;
    assert!(
        update_err.is_err(),
        "append-only UPDATE trigger must remain intact"
    );

    let delete_err = sqlx::query("DELETE FROM usage_events WHERE request_id = $1")
        .bind(req_id)
        .execute(&admin_pool)
        .await;
    assert!(
        delete_err.is_err(),
        "append-only DELETE trigger must remain intact"
    );

    app_pool.close().await;
    admin_pool.close().await;
    postgres.stop().await?;
    Ok(())
}
