import * as Result from "effect/Result";
import { fillRandomBytes } from "../../random/secure-bytes/index.ts";
import { generateRandomTextIdWithSource } from "./generation.ts";
import type {
	RandomTextIdAlphabet,
	RandomTextIdAlphabetError,
	RandomTextIdError,
	RandomTextIdOptions,
} from "./generation.ts";

export type {
	RandomTextIdAlphabet,
	RandomTextIdAlphabetError,
	RandomTextIdError,
	RandomTextIdOptions,
};

/** Explicit alphabet choices; custom alphabets use parseRandomTextIdAlphabet. */
export const RANDOM_TEXT_ID_ALPHABETS = {
	lowercaseHex: "0123456789abcdef" as RandomTextIdAlphabet,
	lowercaseAlphanumeric:
		"0123456789abcdefghijklmnopqrstuvwxyz" as RandomTextIdAlphabet,
	mixedCaseAlphanumeric:
		"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz" as RandomTextIdAlphabet,
	base64Url:
		"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_" as RandomTextIdAlphabet,
} as const;

/**
 * Parses distinct ASCII characters without normalization or case conversion.
 * Explicit whitespace and control characters are allowed. Duplicate characters
 * are rejected so that each character has the same sampling probability.
 */
export function parseRandomTextIdAlphabet(
	symbols: string,
): Result.Result<RandomTextIdAlphabet, RandomTextIdAlphabetError> {
	if (symbols.length < 2 || symbols.length > 128) {
		return Result.fail({ kind: "invalid-alphabet-length" });
	}
	const seen = new Set<number>();
	for (let index = 0; index < symbols.length; index += 1) {
		const code = symbols.charCodeAt(index);
		if (code > 127) {
			return Result.fail({ kind: "non-ascii-alphabet", index });
		}
		if (seen.has(code)) {
			return Result.fail({
				kind: "duplicate-alphabet-character",
				index,
			});
		}
		seen.add(code);
	}
	return Result.succeed(symbols as RandomTextIdAlphabet);
}

/**
 * Generates exactly length characters with unbiased secure sampling. The result
 * has length * log2(alphabet.length) bits of entropy and contains no timestamp.
 * It is ordinary public text; applications with persistent ID namespaces must
 * handle collisions. Memory exhaustion remains a runtime allocation failure.
 * This function parses the alphabet again, so an invalid alphabet, such as a
 * string that a cast typed as RandomTextIdAlphabet, returns its alphabet error
 * before any sampling.
 */
export function generateRandomTextId(
	options: RandomTextIdOptions,
): Result.Result<string, RandomTextIdError> {
	const alphabet = parseRandomTextIdAlphabet(options.alphabet);
	if (Result.isFailure(alphabet)) {
		return alphabet;
	}
	return generateRandomTextIdWithSource(
		{ alphabet: alphabet.success, length: options.length },
		fillRandomBytes,
	);
}
