import { ENGLISH_WORDS } from "../../encoding/english-words/index.ts";
import type { RandomBytesError } from "../../random/secure-bytes/index.ts";
import type { Result } from "../../results/index.ts";
import { callWithResult, createErrorResult } from "../../results/index.ts";
import type { RandomWordIdError, RandomWordIdOptions } from "./index.ts";

export function generateRandomWordIdWithSource(
	{ wordCount }: RandomWordIdOptions,
	randomFillFn: (
		output: Uint8Array<ArrayBuffer>,
	) => Result<void, RandomBytesError>,
): Result<string, RandomWordIdError> {
	if (
		!Number.isSafeInteger(wordCount) ||
		wordCount <= 0 ||
		wordCount > 0xffff_ffff
	) {
		return createErrorResult({ kind: "invalid-length" });
	}
	const words: Array<string> = [];
	const random = new Uint8Array(Math.min(wordCount, 128) * 2);

	while (words.length < wordCount) {
		const count = Math.min(wordCount - words.length, random.length / 2);
		const chunk = random.subarray(0, count * 2);
		const filled = randomFillFn(chunk);
		if (filled.kind === "error") {
			words.fill("");
			random.fill(0);
			return filled;
		}
		for (let index = 0; index < chunk.length; index += 2) {
			// Each 11-bit index has 32 preimages among uniformly random 16-bit samples.
			const wordIndex = (chunk[index]! | (chunk[index + 1]! << 8)) & 2047;
			words.push(ENGLISH_WORDS[wordIndex]!);
		}
	}
	random.fill(0);
	const text = callWithResult(() => words.join("-"));
	return text.kind === "error"
		? createErrorResult({ kind: "invalid-length" })
		: text;
}
