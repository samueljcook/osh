import type { RandomBytesError } from "../../random/secure-bytes/index.ts";
import type { Result } from "../../results/index.ts";
import { callWithResult, createErrorResult } from "../../results/index.ts";
import type { RandomTextIdOptions, RandomTextIdError } from "./index.ts";

export function generateRandomTextIdWithSource(
	{ alphabet, length }: RandomTextIdOptions,
	randomFillFn: (
		output: Uint8Array<ArrayBuffer>,
	) => Result<void, RandomBytesError>,
): Result<string, RandomTextIdError> {
	if (!Number.isSafeInteger(length) || length <= 0) {
		return createErrorResult({ kind: "invalid-length" });
	}
	const allocated = callWithResult(() => new Uint8Array(length));
	if (allocated.kind === "error") {
		return createErrorResult({ kind: "invalid-length" });
	}
	const output = allocated.value;
	const random = new Uint8Array(Math.min(length, 256));
	const acceptedValues = Math.floor(256 / alphabet.length) * alphabet.length;
	let written = 0;
	while (written < output.length) {
		const chunk = random.subarray(
			0,
			Math.min(output.length - written, random.length),
		);
		const filled = randomFillFn(chunk);
		if (filled.kind === "error") {
			output.fill(0);
			random.fill(0);
			return filled;
		}
		for (const byte of chunk) {
			if (byte < acceptedValues) {
				output[written] = alphabet.charCodeAt(byte % alphabet.length);
				written += 1;
			}
		}
	}
	// Every byte is ASCII, so UTF-8 decoding preserves the selected characters.
	const text = callWithResult(() => new TextDecoder().decode(output));
	output.fill(0);
	random.fill(0);
	return text.kind === "error"
		? createErrorResult({ kind: "invalid-length" })
		: text;
}
