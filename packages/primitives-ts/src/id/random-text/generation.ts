import * as Result from "effect/Result";
import { MAX_RANDOM_TEXT_LENGTH } from "../../contract.ts";
import type { RandomBytesError } from "../../random/secure-bytes/index.ts";

declare const RANDOM_ID_ALPHABET: unique symbol;

/** An alphabet of 2–128 distinct ASCII characters, produced by parsing or a named constant. */
export type RandomTextIdAlphabet = string & {
	readonly [RANDOM_ID_ALPHABET]: true;
};

/** A malformed random-ID alphabet. */
export type RandomTextIdAlphabetError =
	/** Alphabet contains fewer than 2 or more than 128 characters. */
	| { readonly kind: "invalid-alphabet-length" }
	| {
			/** Alphabet character validation failure category. */
			readonly kind:
				| "non-ascii-alphabet"
				| "duplicate-alphabet-character";
			/** Zero-based code-unit index of the offending character in the alphabet string. */
			readonly index: number;
	  };

/** A malformed identifier length or a secure-randomness failure. */
export type RandomTextIdError =
	/** Requested identifier length is not a positive integer up to `MAX_RANDOM_TEXT_LENGTH`. */
	{ readonly kind: "invalid-length" } | RandomBytesError;

/** Explicit alphabet and character count for a random text identifier. */
export type RandomTextIdOptions = {
	/** Validated ASCII alphabet from which characters are sampled uniformly. */
	readonly alphabet: RandomTextIdAlphabet;
	/** A positive integer up to 268,435,455. ASCII character and byte counts are equal. */
	readonly length: number;
};

let asciiDecoder: TextDecoder | undefined;

export function generateRandomTextIdWithSource(
	{ alphabet, length }: RandomTextIdOptions,
	randomFillFn: (
		output: Uint8Array<ArrayBuffer>,
	) => Result.Result<void, RandomBytesError>,
): Result.Result<string, RandomTextIdError> {
	if (
		!Number.isSafeInteger(length) ||
		length <= 0 ||
		length > MAX_RANDOM_TEXT_LENGTH
	) {
		return Result.fail({ kind: "invalid-length" });
	}
	const output = new Uint8Array(length);
	const random = new Uint8Array(Math.min(length, 256));
	const acceptedValues = Math.floor(256 / alphabet.length) * alphabet.length;
	let written = 0;
	while (written < output.length) {
		const chunk = random.subarray(
			0,
			Math.min(output.length - written, random.length),
		);
		const filled = randomFillFn(chunk);
		if (Result.isFailure(filled)) {
			output.fill(0);
			random.fill(0);
			return Result.fail(filled.failure);
		}
		for (const byte of chunk) {
			if (byte < acceptedValues) {
				output[written] = alphabet.charCodeAt(byte % alphabet.length);
				written += 1;
			}
		}
	}
	asciiDecoder ??= new TextDecoder();
	// Every byte is ASCII, so UTF-8 decoding preserves the selected characters.
	const text = asciiDecoder.decode(output);
	output.fill(0);
	random.fill(0);
	return Result.succeed(text);
}
