import * as Result from "effect/Result";

/** A failure to obtain secure randomness from Web Crypto. */
export type RandomBytesError =
	/** Runtime does not expose `globalThis.crypto.getRandomValues`. */
	| { readonly kind: "random-unavailable" }
	/** Underlying `crypto.getRandomValues` call threw an error. */
	| {
			readonly kind: "random-failed";
			/** Underlying exception thrown by `crypto.getRandomValues`. */
			readonly cause: unknown;
	  };

/**
 * Fills the entire array using Web Crypto in browsers or Node.js. Requests are
 * split at the platform's 65,536-byte limit. A failure clears the entire array,
 * including bytes from earlier successful requests. An empty array succeeds
 * without consulting the random source.
 */
export function fillRandomBytes(
	output: Uint8Array<ArrayBuffer>,
): Result.Result<void, RandomBytesError> {
	if (output.length === 0) {
		return Result.succeed(undefined);
	}
	const crypto = globalThis.crypto;
	if (crypto === undefined || typeof crypto.getRandomValues !== "function") {
		output.fill(0);
		return Result.fail({ kind: "random-unavailable" });
	}
	// Web Crypto reports platform failures by throwing; this adapter returns them.
	const filled = Result.try({
		try: () => {
			for (let offset = 0; offset < output.length; offset += 65_536) {
				crypto.getRandomValues(
					output.subarray(offset, offset + 65_536),
				);
			}
		},
		catch: (cause): RandomBytesError => {
			return {
				kind: "random-failed",
				cause,
			};
		},
	});
	if (Result.isFailure(filled)) {
		output.fill(0);
		return filled;
	}
	return Result.succeed(undefined);
}
