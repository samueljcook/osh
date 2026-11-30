import type { BigIntStats } from "node:fs";

export function readErrorCode(error: unknown): string | undefined {
	return typeof error === "object" &&
		error !== null &&
		"code" in error &&
		typeof error.code === "string"
		? error.code
		: undefined;
}

/** Windows volume serial numbers occupy the low 32 bits of libuv's device field. */
export function testSameFile(input: {
	readonly opened: BigIntStats;
	readonly current: BigIntStats;
}): boolean {
	const openedDev =
		process.platform === "win32"
			? BigInt.asUintN(32, input.opened.dev)
			: input.opened.dev;
	const currentDev =
		process.platform === "win32"
			? BigInt.asUintN(32, input.current.dev)
			: input.current.dev;
	return openedDev === currentDev && input.opened.ino === input.current.ino;
}
