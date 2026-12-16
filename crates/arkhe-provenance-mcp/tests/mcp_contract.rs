//! Teste de contrato federado MCP para `arkhe-solana-provenance-mcp`.

#[test]
fn contrato_binario_arkhe_solana_provenance_mcp_e_ferramentas_declaradas() {
    let bin_path = env!("CARGO_BIN_EXE_arkhe-solana-provenance-mcp");
    assert!(
        bin_path.ends_with("arkhe-solana-provenance-mcp"),
        "binário esperado deve terminar com arkhe-solana-provenance-mcp, recebido: {bin_path}"
    );

    let server_src = include_str!("../src/server.rs");
    for tool in [
        "verify_provenance",
        "verify_anchor_transaction",
        "get_royalty_status",
        "get_runtime_evidence",
    ] {
        assert!(
            server_src.contains(tool),
            "ferramenta MCP federada ausente em arkhe-solana-provenance-mcp: {tool}"
        );
    }
}
