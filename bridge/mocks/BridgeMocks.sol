// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {ERC20} from "@openzeppelin/contracts/token/ERC20/ERC20.sol";

/// @notice Mock ERC20 token (USDC / ARKHE) for local Hardhat bridge simulation tests.
contract MockERC20 is ERC20 {
    uint8 private immutable _decimals;

    constructor(string memory name_, string memory symbol_, uint8 decimals_) ERC20(name_, symbol_) {
        _decimals = decimals_;
    }

    function decimals() public view override returns (uint8) {
        return _decimals;
    }

    function mint(address to, uint256 amount) external {
        _mint(to, amount);
    }

    function burnFrom(address from, uint256 amount) external {
        _burn(from, amount);
    }
}

/// @notice Mock Circle CCTP TokenMessenger simulating burn-and-nonce issuance (V1 + V2 hooks).
contract MockTokenMessenger {
    uint64 public nextNonce = 1;
    uint256 public totalBurned;
    bytes32 public lastMintRecipient;
    bytes32 public lastDestinationCaller;
    uint32 public lastDestinationDomain;
    uint256 public lastMaxFee;
    uint32 public lastMinFinalityThreshold;
    bytes public lastHookData;

    event BurnDeposited(
        uint64 indexed nonce,
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        bytes32 destinationCaller,
        bytes hookData
    );

    event BurnDepositedWithHook(
        uint64 indexed nonce,
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        bytes32 destinationCaller,
        uint256 maxFee,
        uint32 minFinalityThreshold,
        bytes hookData
    );

    event BurnDepositedWithHook(
        uint64 indexed nonce,
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        bytes32 destinationCaller,
        uint256 maxFee,
        uint32 minFinalityThreshold,
        bytes hookData
    );

    function depositForBurn(
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        address burnToken
    ) external returns (uint64 nonce) {
        return _burn(amount, destinationDomain, mintRecipient, burnToken, bytes32(0), "");
    }

    function depositForBurnWithCaller(
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        address burnToken,
        bytes32 destinationCaller
    ) external returns (uint64 nonce) {
        return _burn(amount, destinationDomain, mintRecipient, burnToken, destinationCaller, "");
    }

    function depositForBurnWithHook(
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        address burnToken,
        bytes32 destinationCaller,
        uint256,
        uint32,
        bytes calldata hookData
    ) external returns (uint64 nonce) {
        return _burn(amount, destinationDomain, mintRecipient, burnToken, destinationCaller, hookData);
    }

    function depositForBurnWithHook(
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        address burnToken,
        bytes32 destinationCaller,
        uint256 maxFee,
        uint32 minFinalityThreshold,
        bytes calldata hookData
    ) external returns (uint64 nonce) {
        nonce = _burn(amount, destinationDomain, mintRecipient, burnToken, destinationCaller);
        lastMaxFee = maxFee;
        lastMinFinalityThreshold = minFinalityThreshold;
        lastHookData = hookData;
        emit BurnDepositedWithHook(
            nonce,
            amount,
            destinationDomain,
            mintRecipient,
            destinationCaller,
            maxFee,
            minFinalityThreshold,
            hookData
        );
    }

    function depositForBurnWithHook(
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        address burnToken,
        bytes32 destinationCaller,
        uint256 maxFee,
        uint32 minFinalityThreshold,
        bytes calldata hookData
    ) external returns (uint64 nonce) {
        nonce = _burn(amount, destinationDomain, mintRecipient, burnToken, destinationCaller);
        lastMaxFee = maxFee;
        lastMinFinalityThreshold = minFinalityThreshold;
        lastHookData = hookData;
        emit BurnDepositedWithHook(
            nonce,
            amount,
            destinationDomain,
            mintRecipient,
            destinationCaller,
            maxFee,
            minFinalityThreshold,
            hookData
        );
    }

    function _burn(
        uint256 amount,
        uint32 destinationDomain,
        bytes32 mintRecipient,
        address burnToken,
        bytes32 destinationCaller,
        bytes memory hookData
    ) internal returns (uint64 nonce) {
        MockERC20(burnToken).transferFrom(msg.sender, address(this), amount);
        MockERC20(burnToken).burnFrom(address(this), amount);

        nonce = nextNonce++;
        totalBurned += amount;
        lastMintRecipient = mintRecipient;
        lastDestinationCaller = destinationCaller;
        lastDestinationDomain = destinationDomain;
        lastHookData = hookData;

        emit BurnDeposited(
            nonce,
            amount,
            destinationDomain,
            mintRecipient,
            destinationCaller,
            hookData
        );
    }
}

/// @notice Mock Circle CCTP MessageTransmitter simulating attestation check and USDC minting.
contract MockMessageTransmitter {
    MockERC20 public immutable usdc;
    bytes32 public requiredAttestationHash;
    mapping(bytes32 => bool) public usedMessages;

    event MessageReceived(bytes32 indexed messageHash, address indexed recipient, uint256 amount);

    constructor(address usdcToken, bytes32 expectedAttestationHash) {
        usdc = MockERC20(usdcToken);
        requiredAttestationHash = expectedAttestationHash;
    }

    function receiveMessage(
        bytes calldata message,
        bytes calldata attestation
    ) external returns (bool success) {
        if (keccak256(attestation) != requiredAttestationHash) {
            return false;
        }
        bytes32 msgHash = keccak256(message);
        if (usedMessages[msgHash]) {
            return false;
        }
        usedMessages[msgHash] = true;

        // Parse mintRecipient (bytes 184..216) and amount (bytes 216..248) from CCTP V2 BurnMessage.
        require(message.length >= 248, "short CCTP V2 message");
        bytes32 mintRecipient = bytes32(message[184:216]);
        uint256 amount = uint256(bytes32(message[216:248]));
        address recipient = address(uint160(uint256(mintRecipient)));
        usdc.mint(recipient, amount);
        emit MessageReceived(msgHash, recipient, amount);
        return true;
    }
}

/// @notice Mock Wormhole NTT Manager simulating outbound capacity and lock/burn transfer.
contract MockNttManager {
    MockERC20 public immutable token;
    uint64 public nextSequence = 1;
    uint256 public outboundCapacity;
    bytes public lastInstructions;
    bool public failInboundDelivery;
    uint256 public inboundShortfall;

    event NttTransferInitiated(
        uint64 indexed sequence,
        uint256 amount,
        uint16 recipientChain,
        bytes32 recipient,
        bool shouldQueue
    );

    event NttInboundCompleted(bytes32 indexed vaaHash, address indexed recipient, uint256 amount);

    constructor(address token_, uint256 initialCapacity) {
        token = MockERC20(token_);
        outboundCapacity = initialCapacity;
    }

    function setOutboundCapacity(uint256 cap) external {
        outboundCapacity = cap;
    }

    function setFailInboundDelivery(bool fail_) external {
        failInboundDelivery = fail_;
    }

    function setInboundShortfall(uint256 shortfall_) external {
        inboundShortfall = shortfall_;
    }

    function getCurrentOutboundCapacity() external view returns (uint256) {
        return outboundCapacity;
    }

    function completeInboundTransfer(
        bytes32 vaaHash,
        address recipient,
        uint256 amount
    ) external {
        if (failInboundDelivery) {
            revert("MockNttManager: inbound delivery failed");
        }
        uint256 toMint = amount > inboundShortfall ? amount - inboundShortfall : 0;
        if (toMint > 0) {
            token.mint(recipient, toMint);
        }
        emit NttInboundCompleted(vaaHash, recipient, toMint);
    }

    function transfer(
        uint256 amount,
        uint16 recipientChain,
        bytes32 recipient,
        bytes32,
        bool shouldQueue,
        bytes memory transceiverInstructions
    ) external payable returns (uint64 msgId) {
        token.transferFrom(msg.sender, address(this), amount);
        if (outboundCapacity >= amount) {
            outboundCapacity -= amount;
        }
        lastInstructions = transceiverInstructions;
        msgId = nextSequence++;
        emit NttTransferInitiated(msgId, amount, recipientChain, recipient, shouldQueue);
    }

    event NttInboundCompleted(bytes32 indexed vaaHash, address indexed recipient, uint256 amount);

    function completeInboundTransfer(
        bytes32 vaaHash,
        address recipient,
        uint256 amount
    ) external {
        token.mint(recipient, amount);
        emit NttInboundCompleted(vaaHash, recipient, amount);
    }
}

/// @notice Mock Wormhole Core Bridge simulating VAA parsing & signature verification.
contract MockWormholeCore {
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

    function encodeMockVm(
        uint16 emitterChainId,
        bytes32 emitterAddress,
        uint64 sequence,
        bytes calldata payload,
        bool valid
    ) external pure returns (bytes memory) {
        return abi.encode(emitterChainId, emitterAddress, sequence, payload, valid);
    }

    function parseAndVerifyVM(
        bytes calldata encodedVM
    ) external view returns (VM memory vm, bool valid, string memory reason) {
        (
            uint16 emitterChainId,
            bytes32 emitterAddress,
            uint64 sequence,
            bytes memory payload,
            bool isValid
        ) = abi.decode(encodedVM, (uint16, bytes32, uint64, bytes, bool));

        vm = VM({
            version: 1,
            timestamp: uint32(block.timestamp),
            nonce: 0,
            emitterChainId: emitterChainId,
            emitterAddress: emitterAddress,
            sequence: sequence,
            consistencyLevel: 15,
            payload: payload,
            guardianSetIndex: 4,
            hash: keccak256(abi.encode(emitterChainId, emitterAddress, sequence, payload))
        });

        if (!isValid) {
            return (vm, false, "invalid guardian quorum");
        }
        return (vm, true, "");
    }
}
