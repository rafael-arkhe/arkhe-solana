//! Binary codecs for Wormhole NTT envelopes (`TransceiverMessage`, `NttManagerMessage`,
//! `NativeTokenTransfer`) and the canonical `ARKHE_NTT_PAYLOAD_V1` payload.

pub use crate::vaa::{
    arkhe_ntt_payload_v1_tag, decode_arkhe_ntt_payload_v1, decode_arkhe_ntt_payload_v1_raw,
    decode_native_token_transfer, decode_ntt_manager_message, decode_transceiver_message,
    decode_wormhole_ntt_envelope, decode_wormhole_ntt_envelope_with_expected,
    encode_arkhe_ntt_payload_v1, encode_arkhe_ntt_payload_v1_with_nonce,
    encode_native_token_transfer, encode_ntt_manager_message, encode_transceiver_message,
    encode_wormhole_ntt_envelope, normalize_bytes32_id, ntt_manager_message_digest,
    NativeTokenTransfer, NttManagerMessage, TransceiverMessage, ARKHE_NTT_PAYLOAD_V1_LEN,
    DEFAULT_NTT_TRIMMED_DECIMALS, DEFAULT_SOLANA_NTT_MANAGER_ADDRESS, NATIVE_TOKEN_TRANSFER_PREFIX,
    WH_TRANSCEIVER_PAYLOAD_PREFIX,
};
