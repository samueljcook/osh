import * as Result from "effect/Result";
import type { BrowserHistoryEntry } from "../dom/history.ts";
import {
	moveHistory,
	readBrowserHistoryEntry,
	writeBrowserHistoryEntry,
} from "../dom/history.ts";
import { createRandomId } from "../random-id.ts";
import { transitionNav } from "./candidate-slot.ts";
import type { CommittedFrame } from "./core-state.ts";
import type {
	ArrivedEntryLocation,
	ClientCtx,
	DepartedEntryLocation,
	UnsettledTraversal,
} from "./ctx.ts";
import { getCoreState } from "./state.ts";
import { readDestination } from "./targets.ts";

export type ReturnInitiation =
	| { readonly kind: "not-applicable" }
	| { readonly kind: "moving" }
	| { readonly kind: "settled" }
	| { readonly kind: "replaced-frame"; readonly frame: CommittedFrame }
	| { readonly kind: "failed"; readonly cause: unknown };

/** Whether a restoration `popstate` landed back on the entry that a cancelled traversal left. */
export function checkReturnedToDepartedEntry(input: {
	readonly departed: DepartedEntryLocation;
	readonly arrived: BrowserHistoryEntry;
}): boolean {
	const { departed, arrived } = input;
	if (
		departed.navigationIndex !== undefined &&
		arrived.navigationIndex !== undefined
	) {
		return arrived.navigationIndex === departed.navigationIndex;
	}
	if (arrived.position !== undefined && departed.position !== undefined) {
		return (
			arrived.position.epoch === departed.position.epoch &&
			arrived.position.index === departed.position.index &&
			(departed.entryKey === undefined ||
				arrived.entryKey === departed.entryKey)
		);
	}
	if (arrived.entryKey !== undefined) {
		return arrived.entryKey === departed.entryKey;
	}
	return arrived.position === undefined;
}

function measureReturnDistance(
	traversal: UnsettledTraversal,
): number | undefined {
	const { departed, arrived } = traversal;
	if (
		departed.navigationIndex !== undefined &&
		arrived.navigationIndex !== undefined
	) {
		const distance = departed.navigationIndex - arrived.navigationIndex;
		return distance === 0 ? undefined : distance;
	}
	if (
		departed.position !== undefined &&
		arrived.position !== undefined &&
		departed.position.epoch === arrived.position.epoch &&
		departed.position.index !== arrived.position.index
	) {
		return departed.position.index - arrived.position.index;
	}
	return undefined;
}

function checkBrowserAtArrivedEntry(arrived: ArrivedEntryLocation): boolean {
	const current = readBrowserHistoryEntry();
	if (
		Result.isFailure(current) ||
		current.success.entryKey !== arrived.entryKey
	) {
		return false;
	}
	if (arrived.navigationIndex !== undefined) {
		return (
			current.success.navigationIndex === arrived.navigationIndex &&
			readDestination(new URL(current.success.href)) ===
				readDestination(new URL(arrived.href))
		);
	}
	return current.success.href === arrived.href;
}

/**
 * Restores browser history after a cancelled traversal by moving back when the
 * entry distance is known, or by replacing the arrived entry in a new epoch.
 */
export function initiateReturnToDepartedEntry(
	ctx: ClientCtx,
	traversal: UnsettledTraversal,
): ReturnInitiation {
	const frame = getCoreState(ctx).frame;
	const distance = measureReturnDistance(traversal);
	if (
		distance !== undefined &&
		checkBrowserAtArrivedEntry(traversal.arrived)
	) {
		const returning = transitionNav(ctx.navMachine, {
			kind: "return",
			departed: {
				entryKey: frame?.entryKey,
				position: traversal.departed.position,
				navigationIndex: traversal.departed.navigationIndex,
			},
		});
		ctx.navMachine = returning;
		const moved = moveHistory(distance);
		if (ctx.navMachine !== returning) {
			return { kind: "settled" };
		}
		if (Result.isFailure(moved)) {
			ctx.navMachine = transitionNav(ctx.navMachine, { kind: "vacate" });
			return { kind: "failed", cause: moved.failure };
		}
		ctx.navMachine = transitionNav(returning, { kind: "moved" });
		return { kind: "moving" };
	}
	ctx.navMachine = transitionNav(ctx.navMachine, { kind: "vacate" });
	if (frame === undefined) {
		return { kind: "settled" };
	}
	const rewritten = writeBrowserHistoryEntry({
		href: frame.href,
		placement: "replace-in-new-epoch",
		userState: frame.historyState,
		entryKey: createRandomId(),
	});
	if (Result.isFailure(rewritten)) {
		return { kind: "failed", cause: rewritten.failure };
	}
	const entry = rewritten.success;
	return {
		kind: "replaced-frame",
		frame: {
			...frame,
			entryKey: entry.entryKey,
			entryPosition: entry.position,
			entryNavigationIndex: entry.navigationIndex,
		},
	};
}
