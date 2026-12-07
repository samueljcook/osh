import * as Effect from "effect/Effect";
import { encodeBytes } from "primitives-ts/encoding/binary-to-text";

const UTF8_ENCODER = new TextEncoder();
const DESTINATION_KEY_BYTE_LEN = 16;

/**
 * Computes the 32-character lowercase hexadecimal SHA-256 prefix (first 16
 * bytes) of `destination` using Web Crypto (`crypto.subtle`), matching Rust's
 * `create_destination_key`. Returns `undefined` when `crypto.subtle` is
 * unavailable (for example, on non-localhost plain-HTTP origins) or rejects.
 */
export function computeDestinationKey(
	destination: string,
	options?: { readonly subtle: Pick<SubtleCrypto, "digest"> | undefined },
): Effect.Effect<string | undefined> {
	const subtle =
		options !== undefined ? options.subtle : globalThis.crypto?.subtle;
	if (subtle === undefined) {
		return Effect.succeed(undefined);
	}
	return Effect.tryPromise({
		try: async () => {
			const digest = await subtle.digest(
				"SHA-256",
				UTF8_ENCODER.encode(destination),
			);
			return encodeBytes(
				new Uint8Array(digest, 0, DESTINATION_KEY_BYTE_LEN),
				{ encoding: "hex-lower" },
			);
		},
		catch: () => undefined,
	}).pipe(Effect.orElseSucceed(() => undefined));
}
