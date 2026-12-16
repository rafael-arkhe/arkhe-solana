//! Teste de contrato parametrizado para `EvidenceQueryService` (`GetEvidence` e `GetObject`)
//! sobre malha mTLS gRPC canônica (`arkhe-federation-proto`).

use arkhe_federation_proto::tonic::{self, Request, Response, Status};
use arkhe_federation_proto::{
    connect_mtls_channel, EvidenceEnvelope, EvidenceQueryService, EvidenceQueryServiceClient,
    EvidenceQueryServiceServer, GetEvidenceRequest, GetEvidenceResponse, GetObjectRequest,
    GetObjectResponse, MtlsMaterials, ObjectKind, PROTOCOL_VERSION,
};
use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, KeyPair};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;

fn generate_mtls_pair() -> (MtlsMaterials, MtlsMaterials) {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::default();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let mut ca_dn = DistinguishedName::new();
    ca_dn.push(DnType::CommonName, "arkhe-solana-contract-ca");
    ca_params.distinguished_name = ca_dn;
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let ca_pem = ca_cert.pem().into_bytes();

    let issue = |cn: &str| {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, cn);
        params.distinguished_name = dn;
        let cert = params.signed_by(&key, &ca_cert, &ca_key).unwrap();
        MtlsMaterials {
            ca_cert_pem: ca_pem.clone(),
            cert_pem: cert.pem().into_bytes(),
            key_pem: key.serialize_pem().into_bytes(),
        }
    };
    (issue("arkhe-runtime.local"), issue("arkhe-solana.local"))
}

struct ContractEvidenceServer;

#[tonic::async_trait]
impl EvidenceQueryService for ContractEvidenceServer {
    async fn get_evidence(
        &self,
        request: Request<GetEvidenceRequest>,
    ) -> Result<Response<GetEvidenceResponse>, Status> {
        let req = request.into_inner();
        if req.protocol_version != PROTOCOL_VERSION {
            return Err(Status::failed_precondition("protocol_version mismatch"));
        }
        Ok(Response::new(GetEvidenceResponse {
            protocol_version: PROTOCOL_VERSION.to_string(),
            found: true,
            envelope: Some(EvidenceEnvelope {
                protocol_version: PROTOCOL_VERSION.to_string(),
                record_hash: req.digest,
                kind: "work-authorization".to_string(),
                tenant_id: req.tenant_id,
                ..Default::default()
            }),
        }))
    }

    async fn get_object(
        &self,
        request: Request<GetObjectRequest>,
    ) -> Result<Response<GetObjectResponse>, Status> {
        let req = request.into_inner();
        if req.protocol_version != PROTOCOL_VERSION {
            return Err(Status::failed_precondition("protocol_version mismatch"));
        }
        let payload = format!("canonical-bytes:kind={}", req.kind).into_bytes();
        Ok(Response::new(GetObjectResponse {
            protocol_version: PROTOCOL_VERSION.to_string(),
            found: true,
            kind: req.kind,
            digest: req.digest,
            payload,
        }))
    }
}

#[tokio::test]
async fn parameterized_evidence_query_contract_covers_five_object_kinds() {
    let (server_mtls, client_mtls) = generate_mtls_pair();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let incoming = TcpListenerStream::new(listener);

    let srv_tls = server_mtls.server_tls_config();
    let handle = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .tls_config(srv_tls)
            .unwrap()
            .add_service(EvidenceQueryServiceServer::new(ContractEvidenceServer))
            .serve_with_incoming(incoming)
            .await
            .unwrap();
    });

    let ch = connect_mtls_channel(
        &format!("https://{addr}"),
        "localhost",
        &client_mtls,
        Duration::from_secs(5),
    )
    .await
    .expect("mTLS channel");
    let mut client = EvidenceQueryServiceClient::new(ch);

    let ev = client
        .get_evidence(GetEvidenceRequest {
            protocol_version: PROTOCOL_VERSION.to_string(),
            tenant_id: "tenant-solana".to_string(),
            digest: vec![0xAA; 32],
        })
        .await
        .expect("get_evidence ok")
        .into_inner();
    assert!(ev.found);
    assert_eq!(ev.envelope.unwrap().kind, "work-authorization");

    for kind in [
        ObjectKind::WorkIntent,
        ObjectKind::WorkerExecutionRecord,
        ObjectKind::CalibrationPrediction,
        ObjectKind::CalibrationOutcome,
        ObjectKind::CalibrationReport,
    ] {
        let obj = client
            .get_object(GetObjectRequest {
                protocol_version: PROTOCOL_VERSION.to_string(),
                tenant_id: "tenant-solana".to_string(),
                kind: kind as i32,
                digest: vec![0xBB; 32],
            })
            .await
            .expect("get_object ok")
            .into_inner();
        assert!(obj.found);
        assert_eq!(
            obj.payload,
            format!("canonical-bytes:kind={}", kind as i32).into_bytes()
        );
    }

    handle.abort();
}
