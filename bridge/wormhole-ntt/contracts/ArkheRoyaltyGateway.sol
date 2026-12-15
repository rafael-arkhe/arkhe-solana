// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {AccessControl} from "@openzeppelin/contracts/access/AccessControl.sol";
import {Pausable} from "@openzeppelin/contracts/utils/Pausable.sol";
import {ReentrancyGuard} from "@openzeppelin/contracts/utils/ReentrancyGuard.sol";
import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {SafeERC20} from "@openzeppelin/contracts/token/ERC20/utils/SafeERC20.sol";

/// @notice Minimal Wormhole NTT Manager interface for cross-chain lock/burn transfers.
interface INttManager {
    function transfer(
        uint256 amount,
        uint16 recipientChain,
        bytes32 recipient,
        bytes32 refundAddress,
        bool shouldQueue,
        bytes memory transceiverInstructions
    ) external payable returns (uint64 msgId);

    function getCurrentOutboundCapacity() external view returns (uint256);

    function completeInboundTransfer(
        bytes32 vaaHash,
        address recipient,
        uint256 amount
    ) external;
}

/// @notice Minimal Wormhole Core Bridge interface for VAA verification.
interface IWormholeCore {
    struct VM {
        uint8 version;
        uint32 timestamp;
        uint32 nonce;
        uint16 emitterChainId;
        bytes32 emitterAddress;
        uint64 sequence;
        uint8 consistencyLevel;
        bytes payload;
        uint32 guardianSetIndex;
        bytes32 hash;
    }

    function parseAndVerifyVM(
        bytes calldata encodedVM
    ) external view returns (VM memory vm, bool valid, string memory reason);
}

/// @title ArkheRoyaltyGateway (Wormhole NTT)
/// @notice Cross-chain native token royalty bridge binding Arkhe work IDs and provenance hashes
///         to Wormhole Native Token Transfers (NTT) and guardian-verified VAAs.
/// @dev Requires external smart-contract security audit and testnet soak before mainnet deployment.
contract ArkheRoyaltyGateway is AccessControl, Pausable, ReentrancyGuard {
    using SafeERC20 for IERC20;

    bytes32 public constant RELAYER_ROLE = keccak256("RELAYER_ROLE");
    bytes32 public constant PAUSER_ROLE = keccak256("PAUSER_ROLE");
    bytes32 public constant GOVERNANCE_ROLE = keccak256("GOVERNANCE_ROLE");

    /// @notice Wormhole chain ID for Solana (chain 1).
    uint16 public constant SOLANA_WORMHOLE_CHAIN_ID = 1;

    enum NttMode {
        LOCKING,
        BURNING
    }

    struct OutboundTransfer {
        bytes32 transferId;
        bytes32 workId;
        bytes32 provenanceHash;
        address sender;
        uint256 amount;
        uint16 recipientChain;
        bytes32 recipient;
        uint64 nttSequence;
        NttMode mode;
        uint64 timestamp;
    }

    struct InboundVaaSettlement {
        bytes32 vaaHash;
        bytes32 workId;
        bytes32 provenanceHash;
        uint16 emitterChainId;
        bytes32 emitterAddress;
        uint64 sequence;
        uint256 amount;
        address recipient;
        address relayer;
        uint64 settledAt;
    }

    IERC20 public immutable royaltyToken;
    INttManager public nttManager;
    IWormholeCore public wormhole;
    NttMode public nttMode;

    mapping(uint16 => bool) public allowedChains;
    mapping(uint16 => bytes32) public trustedEmitters;
    mapping(address => mapping(bytes32 => bool)) public usedClientNonces;
    mapping(bytes32 => OutboundTransfer) public outboundTransfers;

    mapping(bytes32 => bool) public consumedVaas;
    mapping(bytes32 => InboundVaaSettlement) public inboundSettlements;

    error ZeroAddress();
    error ZeroAmount();
    error InvalidWorkId();
    error InvalidProvenanceHash();
    error InvalidRecipient();
    error InvalidClientNonce();
    error ChainNotAllowed(uint16 chainId);
    error DuplicateClientNonce(address sender, bytes32 clientNonce);
    error OutboundCapacityExceeded(uint256 requested, uint256 available);
    error InvalidVaa(string reason);
    error UntrustedEmitter(uint16 emitterChainId, bytes32 emitterAddress);
    error VaaAlreadyConsumed(bytes32 vaaHash);
    error ProvenanceBindingMismatch(bytes32 expectedWorkId, bytes32 expectedProvenanceHash);
    error InsufficientGatewayBalance(uint256 requested, uint256 available);
    error TokenDeliveryFailed(address recipient, uint256 expected, uint256 actual);

    event RoyaltyTokensBridged(
        bytes32 indexed transferId,
        bytes32 indexed workId,
        bytes32 indexed provenanceHash,
        address sender,
        uint256 amount,
        uint16 recipientChain,
        bytes32 recipient,
        uint64 nttSequence,
        NttMode mode
    );

    event WormholeRoyaltySettled(
        bytes32 indexed vaaHash,
        bytes32 indexed workId,
        bytes32 indexed provenanceHash,
        uint16 emitterChainId,
        bytes32 emitterAddress,
        uint64 sequence,
        uint256 amount,
        address recipient,
        address relayer
    );

    event TrustedEmitterUpdated(uint16 indexed chainId, bytes32 emitterAddress);
    event ChainAllowedUpdated(uint16 indexed chainId, bool allowed);
    event NttModeUpdated(NttMode previousMode, NttMode newMode);

    constructor(
        address admin,
        address token,
        address manager,
        address wormholeCore,
        NttMode initialMode
    ) {
        if (
            admin == address(0) ||
            token == address(0) ||
            manager == address(0) ||
            wormholeCore == address(0)
        ) {
            revert ZeroAddress();
        }

        _grantRole(DEFAULT_ADMIN_ROLE, admin);
        _grantRole(PAUSER_ROLE, admin);
        _grantRole(GOVERNANCE_ROLE, admin);

        royaltyToken = IERC20(token);
        nttManager = INttManager(manager);
        wormhole = IWormholeCore(wormholeCore);
        nttMode = initialMode;

        allowedChains[SOLANA_WORMHOLE_CHAIN_ID] = true;
        emit ChainAllowedUpdated(SOLANA_WORMHOLE_CHAIN_ID, true);
    }

    /// @notice Locks or burns royalty tokens via Wormhole NTT with provenance hash binding.
    function bridgeRoyaltyTokens(
        bytes32 workId,
        bytes32 provenanceHash,
        uint256 amount,
        uint16 recipientChain,
        bytes32 recipient,
        bool shouldQueue,
        bytes32 clientNonce
    ) external payable nonReentrant whenNotPaused returns (bytes32 transferId, uint64 nttSequence) {
        if (workId == bytes32(0)) revert InvalidWorkId();
        if (provenanceHash == bytes32(0)) revert InvalidProvenanceHash();
        if (amount == 0) revert ZeroAmount();
        if (recipient == bytes32(0)) revert InvalidRecipient();
        if (clientNonce == bytes32(0)) revert InvalidClientNonce();
        if (!allowedChains[recipientChain]) revert ChainNotAllowed(recipientChain);
        if (usedClientNonces[msg.sender][clientNonce]) {
            revert DuplicateClientNonce(msg.sender, clientNonce);
        }

        uint256 capacity = nttManager.getCurrentOutboundCapacity();
        if (!shouldQueue && amount > capacity) {
            revert OutboundCapacityExceeded(amount, capacity);
        }

        usedClientNonces[msg.sender][clientNonce] = true;

        transferId = computeTransferId(
            block.chainid,
            msg.sender,
            workId,
            provenanceHash,
            amount,
            recipientChain,
            recipient,
            clientNonce
        );

        royaltyToken.safeTransferFrom(msg.sender, address(this), amount);
        royaltyToken.forceApprove(address(nttManager), amount);

        bytes memory transceiverInstructions = abi.encode(
            "ARKHE_WORMHOLE_NTT_V1",
            workId,
            provenanceHash,
            clientNonce
        );

        nttSequence = nttManager.transfer{value: msg.value}(
            amount,
            recipientChain,
            recipient,
            bytes32(uint256(uint160(msg.sender))),
            shouldQueue,
            transceiverInstructions
        );

        outboundTransfers[transferId] = OutboundTransfer({
            transferId: transferId,
            workId: workId,
            provenanceHash: provenanceHash,
            sender: msg.sender,
            amount: amount,
            recipientChain: recipientChain,
            recipient: recipient,
            nttSequence: nttSequence,
            mode: nttMode,
            timestamp: uint64(block.timestamp)
        });

        emit RoyaltyTokensBridged(
            transferId,
            workId,
            provenanceHash,
            msg.sender,
            amount,
            recipientChain,
            recipient,
            nttSequence,
            nttMode
        );
    }

    /// @notice Verifies a Wormhole VAA attestation bound to workId and provenanceHash and records settlement.
    /// @dev Restricted to RELAYER_ROLE and protected against replay via consumedVaas[vm.hash].
    function verifyAndCompleteSettlement(
        bytes calldata encodedVm,
        bytes32 expectedWorkId,
        bytes32 expectedProvenanceHash
    ) external nonReentrant whenNotPaused onlyRole(RELAYER_ROLE) returns (bytes32 vaaHash) {
        if (expectedWorkId == bytes32(0)) revert InvalidWorkId();
        if (expectedProvenanceHash == bytes32(0)) revert InvalidProvenanceHash();

        (IWormholeCore.VM memory vm, bool valid, string memory reason) = wormhole
            .parseAndVerifyVM(encodedVm);
        if (!valid) revert InvalidVaa(reason);

        if (
            trustedEmitters[vm.emitterChainId] == bytes32(0) ||
            trustedEmitters[vm.emitterChainId] != vm.emitterAddress
        ) {
            revert UntrustedEmitter(vm.emitterChainId, vm.emitterAddress);
        }

        if (consumedVaas[vm.hash]) revert VaaAlreadyConsumed(vm.hash);

        (
            bytes32 payloadWorkId,
            bytes32 payloadProvenanceHash,
            uint256 amount,
            address recipient
        ) = abi.decode(vm.payload, (bytes32, bytes32, uint256, address));

        if (
            payloadWorkId != expectedWorkId ||
            payloadProvenanceHash != expectedProvenanceHash
        ) {
            revert ProvenanceBindingMismatch(expectedWorkId, expectedProvenanceHash);
        }
        if (amount == 0) revert ZeroAmount();
        if (recipient == address(0)) revert ZeroAddress();

        if (nttMode == NttMode.LOCKING) {
            uint256 gatewayBalance = royaltyToken.balanceOf(address(this));
            if (gatewayBalance < amount) {
                revert InsufficientGatewayBalance(amount, gatewayBalance);
            }
        }

        consumedVaas[vm.hash] = true;
        vaaHash = vm.hash;

        uint256 recipientBalanceBefore = royaltyToken.balanceOf(recipient);

        if (nttMode == NttMode.LOCKING) {
            royaltyToken.safeTransfer(recipient, amount);
        } else {
            nttManager.completeInboundTransfer(vaaHash, recipient, amount);
        }

        uint256 recipientBalanceAfter = royaltyToken.balanceOf(recipient);
        uint256 delivered = recipientBalanceAfter >= recipientBalanceBefore
            ? recipientBalanceAfter - recipientBalanceBefore
            : 0;
        if (delivered < amount) {
            revert TokenDeliveryFailed(recipient, amount, delivered);
        }

        inboundSettlements[vaaHash] = InboundVaaSettlement({
            vaaHash: vaaHash,
            workId: payloadWorkId,
            provenanceHash: payloadProvenanceHash,
            emitterChainId: vm.emitterChainId,
            emitterAddress: vm.emitterAddress,
            sequence: vm.sequence,
            amount: amount,
            recipient: recipient,
            relayer: msg.sender,
            settledAt: uint64(block.timestamp)
        });

        emit WormholeRoyaltySettled(
            vaaHash,
            payloadWorkId,
            payloadProvenanceHash,
            vm.emitterChainId,
            vm.emitterAddress,
            vm.sequence,
            amount,
            recipient,
            msg.sender
        );
    }

    function computeTransferId(
        uint256 chainId,
        address sender,
        bytes32 workId,
        bytes32 provenanceHash,
        uint256 amount,
        uint16 recipientChain,
        bytes32 recipient,
        bytes32 clientNonce
    ) public pure returns (bytes32) {
        return
            keccak256(
                abi.encode(
                    "ARKHE_WORMHOLE_NTT_TRANSFER_V1",
                    chainId,
                    sender,
                    workId,
                    provenanceHash,
                    amount,
                    recipientChain,
                    recipient,
                    clientNonce
                )
            );
    }

    function setTrustedEmitter(
        uint16 chainId,
        bytes32 emitterAddress
    ) external onlyRole(GOVERNANCE_ROLE) {
        trustedEmitters[chainId] = emitterAddress;
        emit TrustedEmitterUpdated(chainId, emitterAddress);
    }

    function setChainAllowed(uint16 chainId, bool allowed) external onlyRole(GOVERNANCE_ROLE) {
        allowedChains[chainId] = allowed;
        emit ChainAllowedUpdated(chainId, allowed);
    }

    function setNttMode(NttMode newMode) external onlyRole(GOVERNANCE_ROLE) {
        NttMode previous = nttMode;
        nttMode = newMode;
        emit NttModeUpdated(previous, newMode);
    }

    function pause() external onlyRole(PAUSER_ROLE) {
        _pause();
    }

    function unpause() external onlyRole(PAUSER_ROLE) {
        _unpause();
    }
}
