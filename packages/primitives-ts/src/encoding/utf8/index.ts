import * as Result from "effect/Result";

const UTF8_ENCODER = new TextEncoder();
const UTF8_DECODER = new TextDecoder("utf-8", { ignoreBOM: true });

/** A malformed UTF-8 byte sequence or an unpaired JavaScript surrogate. */
export type Utf8Error =
	/** Input contains an invalid UTF-8 byte sequence starting at `byteIndex`. */
	| {
			readonly kind: "invalid-utf8";
			/** Zero-based byte offset of the first invalid UTF-8 sequence. */
			readonly byteIndex: number;
	  }
	/** Input contains an unpaired UTF-16 surrogate code unit at `codeUnitIndex`. */
	| {
			readonly kind: "unpaired-surrogate";
			/** Zero-based UTF-16 code-unit offset of the unpaired surrogate. */
			readonly codeUnitIndex: number;
	  };

/** Encodes JavaScript text as UTF-8, with explicit handling of unpaired surrogates. */
export function encodeUtf8(
	text: string,
	options: { readonly invalidText: "reject" | "replace" },
): Result.Result<Uint8Array, Utf8Error> {
	if (options.invalidText === "reject") {
		for (let index = 0; index < text.length; index++) {
			const code = text.charCodeAt(index);
			if (code < 0xd800 || code > 0xdfff) {
				continue;
			}
			const next = text.charCodeAt(index + 1);
			if (code <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) {
				index++;
				continue;
			}
			return Result.fail({
				kind: "unpaired-surrogate",
				codeUnitIndex: index,
			});
		}
	}
	return Result.succeed(UTF8_ENCODER.encode(text));
}

/**
 * Decodes UTF-8 with explicit malformed-input handling. An initial U+FEFF is
 * preserved as text. Replacement uses the WHATWG Encoding Standard's U+FFFD
 * behavior. No Unicode normalization is performed.
 */
export function decodeUtf8(
	bytes: Uint8Array,
	options: { readonly invalidBytes: "reject" | "replace" },
): Result.Result<string, Utf8Error> {
	if (options.invalidBytes === "reject") {
		for (let index = 0; index < bytes.length;) {
			const first = bytes[index]!;
			if (first < 0x80) {
				index++;
				continue;
			}
			const size =
				first >= 0xc2 && first <= 0xdf
					? 2
					: first >= 0xe0 && first <= 0xef
						? 3
						: first >= 0xf0 && first <= 0xf4
							? 4
							: 0;
			if (size === 0 || index + size > bytes.length) {
				return Result.fail({
					kind: "invalid-utf8",
					byteIndex: index,
				});
			}
			const second = bytes[index + 1]!;
			if (
				(first === 0xe0 && second < 0xa0) ||
				(first === 0xed && second >= 0xa0) ||
				(first === 0xf0 && second < 0x90) ||
				(first === 0xf4 && second >= 0x90)
			) {
				return Result.fail({
					kind: "invalid-utf8",
					byteIndex: index,
				});
			}
			for (let offset = 1; offset < size; offset++) {
				const byte = bytes[index + offset]!;
				if (byte < 0x80 || byte > 0xbf) {
					return Result.fail({
						kind: "invalid-utf8",
						byteIndex: index,
					});
				}
			}
			index += size;
		}
	}
	return Result.succeed(UTF8_DECODER.decode(bytes));
}
