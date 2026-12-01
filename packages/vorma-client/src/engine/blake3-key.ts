/*
Pure TypeScript BLAKE3 key computation matching Rust's
`blake3::hash(bytes).to_hex()[..32]`. Used to verify that the document's
bootstrap payload matches `window.location` without embedding raw request paths
or query parameters in HTML.
*/

const IV = new Uint32Array([
	0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
	0x1f83d9ab, 0x5be0cd19,
]);

const MSG_PERMUTATION = [
	2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8,
] as const;

const BLOCK_LEN = 64;
const CHUNK_LEN = 1024;
const CHUNK_START = 1;
const CHUNK_END = 2;
const PARENT = 4;
const ROOT = 8;

const UTF8_ENCODER = new TextEncoder();

type OutputNode = {
	readonly inputCv: Uint32Array;
	readonly blockWords: Uint32Array;
	readonly counter: number;
	readonly blockLen: number;
	readonly flags: number;
};

function rotateRight32(input: {
	readonly value: number;
	readonly bits: number;
}): number {
	return (input.value >>> input.bits) | (input.value << (32 - input.bits));
}

function mixQuarter(input: {
	readonly state: Uint32Array;
	readonly a: number;
	readonly b: number;
	readonly c: number;
	readonly d: number;
	readonly mx: number;
	readonly my: number;
}): void {
	const { state, a, b, c, d, mx, my } = input;
	state[a] = (state[a]! + state[b]! + mx) >>> 0;
	state[d] = rotateRight32({ value: state[d]! ^ state[a]!, bits: 16 }) >>> 0;
	state[c] = (state[c]! + state[d]!) >>> 0;
	state[b] = rotateRight32({ value: state[b]! ^ state[c]!, bits: 12 }) >>> 0;
	state[a] = (state[a]! + state[b]! + my) >>> 0;
	state[d] = rotateRight32({ value: state[d]! ^ state[a]!, bits: 8 }) >>> 0;
	state[c] = (state[c]! + state[d]!) >>> 0;
	state[b] = rotateRight32({ value: state[b]! ^ state[c]!, bits: 7 }) >>> 0;
}

function runRound(input: {
	readonly state: Uint32Array;
	readonly msg: Uint32Array;
}): void {
	const { state, msg } = input;
	mixQuarter({ state, a: 0, b: 4, c: 8, d: 12, mx: msg[0]!, my: msg[1]! });
	mixQuarter({ state, a: 1, b: 5, c: 9, d: 13, mx: msg[2]!, my: msg[3]! });
	mixQuarter({ state, a: 2, b: 6, c: 10, d: 14, mx: msg[4]!, my: msg[5]! });
	mixQuarter({ state, a: 3, b: 7, c: 11, d: 15, mx: msg[6]!, my: msg[7]! });

	mixQuarter({ state, a: 0, b: 5, c: 10, d: 15, mx: msg[8]!, my: msg[9]! });
	mixQuarter({ state, a: 1, b: 6, c: 11, d: 12, mx: msg[10]!, my: msg[11]! });
	mixQuarter({ state, a: 2, b: 7, c: 8, d: 13, mx: msg[12]!, my: msg[13]! });
	mixQuarter({ state, a: 3, b: 4, c: 9, d: 14, mx: msg[14]!, my: msg[15]! });
}

function compressNode(input: {
	readonly node: OutputNode;
	readonly extraFlags: number;
}): Uint32Array {
	const { node, extraFlags } = input;
	const state = new Uint32Array(16);
	state.set(node.inputCv, 0);
	state[8] = IV[0]!;
	state[9] = IV[1]!;
	state[10] = IV[2]!;
	state[11] = IV[3]!;
	state[12] = node.counter >>> 0;
	state[13] = Math.floor(node.counter / 0x100000000) >>> 0;
	state[14] = node.blockLen >>> 0;
	state[15] = (node.flags | extraFlags) >>> 0;

	let msg = new Uint32Array(node.blockWords);
	let permuted = new Uint32Array(16);
	for (let roundIndex = 0; roundIndex < 7; roundIndex += 1) {
		runRound({ state, msg });
		if (roundIndex < 6) {
			for (let index = 0; index < 16; index += 1) {
				permuted[index] = msg[MSG_PERMUTATION[index]!]!;
			}
			const previous = msg;
			msg = permuted;
			permuted = previous;
		}
	}

	for (let index = 0; index < 8; index += 1) {
		state[index] = (state[index]! ^ state[index + 8]!) >>> 0;
		state[index + 8] = (state[index + 8]! ^ node.inputCv[index]!) >>> 0;
	}
	return state;
}

function readLittleEndianWords(input: {
	readonly bytes: Uint8Array;
	readonly start: number;
	readonly length: number;
}): Uint32Array {
	const words = new Uint32Array(16);
	const { bytes, start, length } = input;
	for (let index = 0; index < length; index += 1) {
		const wordIndex = index >>> 2;
		const shift = (index & 3) * 8;
		words[wordIndex] =
			(words[wordIndex]! | (bytes[start + index]! << shift)) >>> 0;
	}
	return words;
}

function buildChunkOutput(input: {
	readonly chunkBytes: Uint8Array;
	readonly chunkCounter: number;
}): OutputNode {
	const { chunkBytes, chunkCounter } = input;
	const blockCount = Math.max(1, Math.ceil(chunkBytes.length / BLOCK_LEN));
	let cv = new Uint32Array(IV);
	for (let blockIndex = 0; blockIndex < blockCount; blockIndex += 1) {
		const start = blockIndex * BLOCK_LEN;
		const length = Math.min(BLOCK_LEN, chunkBytes.length - start);
		const blockWords = readLittleEndianWords({
			bytes: chunkBytes,
			start,
			length,
		});
		let flags = 0;
		if (blockIndex === 0) {
			flags |= CHUNK_START;
		}
		if (blockIndex === blockCount - 1) {
			flags |= CHUNK_END;
			return {
				inputCv: cv,
				blockWords,
				counter: chunkCounter,
				blockLen: length,
				flags,
			};
		}
		const compressed = compressNode({
			node: {
				inputCv: cv,
				blockWords,
				counter: chunkCounter,
				blockLen: length,
				flags,
			},
			extraFlags: 0,
		});
		cv = compressed.slice(0, 8);
	}
	return {
		inputCv: cv,
		blockWords: new Uint32Array(16),
		counter: chunkCounter,
		blockLen: 0,
		flags: CHUNK_START | CHUNK_END,
	};
}

function buildParentOutput(input: {
	readonly leftCv: Uint32Array;
	readonly rightCv: Uint32Array;
}): OutputNode {
	const blockWords = new Uint32Array(16);
	blockWords.set(input.leftCv, 0);
	blockWords.set(input.rightCv, 8);
	return {
		inputCv: IV,
		blockWords,
		counter: 0,
		blockLen: BLOCK_LEN,
		flags: PARENT,
	};
}

function formatFirst16BytesAsHex(words: Uint32Array): string {
	let hex = "";
	for (let wordIndex = 0; wordIndex < 4; wordIndex += 1) {
		const word = words[wordIndex]!;
		for (let byteOffset = 0; byteOffset < 4; byteOffset += 1) {
			const byte = (word >>> (byteOffset * 8)) & 0xff;
			hex += byte.toString(16).padStart(2, "0");
		}
	}
	return hex;
}

/** Computes a 32-character lowercase hexadecimal BLAKE3 key of UTF-8 text. */
export function computeBlake3Key(text: string): string {
	const bytes = UTF8_ENCODER.encode(text);
	if (bytes.length <= CHUNK_LEN) {
		const rootNode = buildChunkOutput({
			chunkBytes: bytes,
			chunkCounter: 0,
		});
		return formatFirst16BytesAsHex(
			compressNode({ node: rootNode, extraFlags: ROOT }),
		);
	}

	const cvStack: Array<Uint32Array> = [];
	let chunkStart = 0;
	let chunkCounter = 0;
	while (chunkStart + CHUNK_LEN < bytes.length) {
		const chunkOutput = buildChunkOutput({
			chunkBytes: bytes.subarray(chunkStart, chunkStart + CHUNK_LEN),
			chunkCounter,
		});
		let nextCv = compressNode({ node: chunkOutput, extraFlags: 0 }).slice(
			0,
			8,
		);
		let totalChunks = chunkCounter + 1;
		while ((totalChunks & 1) === 0) {
			const leftCv = cvStack.pop()!;
			nextCv = compressNode({
				node: buildParentOutput({ leftCv, rightCv: nextCv }),
				extraFlags: 0,
			}).slice(0, 8);
			totalChunks >>>= 1;
		}
		cvStack.push(nextCv);
		chunkStart += CHUNK_LEN;
		chunkCounter += 1;
	}

	let output = buildChunkOutput({
		chunkBytes: bytes.subarray(chunkStart),
		chunkCounter,
	});
	while (cvStack.length > 0) {
		const leftCv = cvStack.pop()!;
		const rightCv = compressNode({ node: output, extraFlags: 0 }).slice(
			0,
			8,
		);
		output = buildParentOutput({ leftCv, rightCv });
	}
	return formatFirst16BytesAsHex(
		compressNode({ node: output, extraFlags: ROOT }),
	);
}
