import * as Result from "effect/Result";
import { ENGLISH_WORDS } from "../../encoding/english-words.ts";
import type { RandomBytesError } from "../../random/secure-bytes/index.ts";

/** A malformed word count or a secure-randomness failure. */
export type RandomWordIdError =
	/** Requested word count is not a positive integer up to 4,294,967,295. */
	{ readonly kind: "invalid-length" } | RandomBytesError;

/** Explicit word count for a hyphen-separated English identifier. */
export type RandomWordIdOptions = {
	/** A positive integer at most 4,294,967,295, the JavaScript array length limit. */
	readonly wordCount: number;
};

export function generateRandomWordIdWithSource(
	{ wordCount }: RandomWordIdOptions,
	randomFillFn: (
		output: Uint8Array<ArrayBuffer>,
	) => Result.Result<void, RandomBytesError>,
): Result.Result<string, RandomWordIdError> {
	if (
		!Number.isSafeInteger(wordCount) ||
		wordCount <= 0 ||
		wordCount > 0xffff_ffff
	) {
		return Result.fail({ kind: "invalid-length" });
	}
	const words: Array<string> = [];
	const random = new Uint8Array(Math.min(wordCount, 128) * 2);

	while (words.length < wordCount) {
		const count = Math.min(wordCount - words.length, random.length / 2);
		const chunk = random.subarray(0, count * 2);
		const filled = randomFillFn(chunk);
		if (Result.isFailure(filled)) {
			words.fill("");
			random.fill(0);
			return Result.fail(filled.failure);
		}
		for (let index = 0; index < chunk.length; index += 2) {
			// Each 11-bit index has 32 preimages among uniformly random 16-bit samples.
			const wordIndex = (chunk[index]! | (chunk[index + 1]! << 8)) & 2047;
			words.push(ENGLISH_WORDS[wordIndex]!);
		}
	}
	random.fill(0);
	return Result.try({
		try: () => words.join("-"),
		catch: (): RandomWordIdError => {
			return { kind: "invalid-length" };
		},
	});
}
