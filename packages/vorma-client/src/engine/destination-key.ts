import * as Effect from "effect/Effect";
import { encodeBytes } from "primitives-ts/encoding/binary-to-text";

const UTF8_ENCODER = new TextEncoder();

/**
 * Computes the 128-character lowercase hexadecimal SHA-512 digest of
 * `destination` using Web Crypto (`crypto.subtle`), matching Rust's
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
				"SHA-512",
				UTF8_ENCODER.encode(destination),
			);
			return encodeBytes(new Uint8Array(digest), {
				encoding: "hex-lower",
			});
		},
		catch: () => undefined,
	}).pipe(Effect.orElseSucceed(() => undefined));
}
