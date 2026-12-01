import {
	callWithResult,
	createErrorResult,
	createSuccessResult,
	type Result,
} from "primitives-ts/results";
import { compareValuesForStructuralEquality } from "primitives-ts/value-comparison";
import { applyDocumentAttrs } from "../dom/document-attrs.js";
import { moveFocusAfterScroll } from "../dom/focus.js";
import { applyHead } from "../dom/head.js";
import {
	readBrowserHistoryEntry,
	writeBrowserHistoryEntry,
	type BrowserHistoryEntry,
	type HistoryStateError,
} from "../dom/history.js";
import { createRandomId } from "../dom/random-id.js";
import { applyScroll, type ScrollTarget } from "../dom/scroll.js";
import { applyStylesheets } from "../dom/stylesheets.js";
import type { AnyPatternMatch } from "../protocol/generated-types.js";
import type { CommitReason } from "../protocol/results.js";
import type { DocumentAttrs } from "../protocol/wire.js";
import { retainClientOutputs } from "./client-output-resources.js";
import type { CoreSlices, Frame, RouteEntry } from "./core-state.js";
import type { ClientCtx } from "./ctx.js";
import { reportFailure } from "./events.js";
import type { PreparedPage } from "./prepare.js";
import { updateState } from "./state.js";

export type CommitFailure = {
	readonly stage: "commit" | "document";
	readonly cause: unknown;
};

/** How a commit writes history. */
export type HistoryEntryWrite =
	/** Adds an entry, or replaces the current one. */
	| { readonly kind: "write"; readonly placement: "push" | "replace" }
	/** Takes the entry that the browser is already on, and writes Vorma's fields to it when it has none. */
	| { readonly kind: "adopt" }
	/** Takes the entry that the document boots on, keeps its key, and starts a new epoch for its position. */
	| { readonly kind: "boot" }
	/** Keeps the committed frame's entry, as a hot update does. */
	| { readonly kind: "keep"; readonly entry: BrowserHistoryEntry };

type CommitInput = {
	readonly prepared: PreparedPage;
	/** The destination, including its hash. */
	readonly href: string;
	readonly historyState: unknown;
	readonly reason: CommitReason;
	/** `skip` leaves the document alone: the server already rendered its head, attributes, and stylesheets. */
	readonly documentUpdate: "apply" | "skip";
	/** Attributes already present on the document when applying a replacement frame before any prior frame committed. */
	readonly previousDocumentAttrs?: DocumentAttrs;
	readonly historyEntry: HistoryEntryWrite;
	readonly scrollIntent: ScrollTarget | undefined;
	/** Fields that change in the same update that sets the frame. */
	readonly stateFields: Partial<CoreSlices> & {
		readonly lifecycle?: "ready" | "boot-failed";
	};
	/** Finalizes operation ownership before synchronous frame and state subscribers run, optionally supplying additional state fields for the atomic publication. */
	readonly beforePublishFn?: () => Partial<CoreSlices> | void;
};

/** Keeps the previous value at a position while it equals the next value. */
function reuseEntry(entries: {
	readonly previous: RouteEntry;
	readonly next: RouteEntry;
}): RouteEntry {
	const { previous, next } = entries;
	if (previous.pattern !== next.pattern) {
		return next;
	}
	const params = compareValuesForStructuralEquality({
		left: previous.params,
		right: next.params,
	})
		? previous.params
		: next.params;
	const splatValues = compareValuesForStructuralEquality({
		left: previous.splatValues,
		right: next.splatValues,
	})
		? previous.splatValues
		: next.splatValues;
	const input = compareValuesForStructuralEquality({
		left: previous.input,
		right: next.input,
	})
		? previous.input
		: next.input;
	const serverOutput = compareValuesForStructuralEquality({
		left: previous.serverOutput,
		right: next.serverOutput,
	})
		? previous.serverOutput
		: next.serverOutput;
	const resourceIdentityMatches =
		previous.clientOutputResources === next.clientOutputResources;
	const canReuseOutput =
		resourceIdentityMatches ||
		(!previous.clientOutputResources?.used &&
			!next.clientOutputResources?.used);
	const clientOutput =
		canReuseOutput &&
		compareValuesForStructuralEquality({
			left: previous.clientOutput,
			right: next.clientOutput,
		})
			? previous.clientOutput
			: next.clientOutput;
	if (
		previous.view === next.view &&
		params === previous.params &&
		splatValues === previous.splatValues &&
		input === previous.input &&
		serverOutput === previous.serverOutput &&
		clientOutput === previous.clientOutput &&
		canReuseOutput
	) {
		return previous;
	}
	return {
		pattern: next.pattern,
		params,
		splatValues,
		input,
		view: next.view,
		serverOutput,
		clientOutput,
		clientOutputResources: next.clientOutputResources,
		match: {
			pattern: next.pattern,
			params,
			splatValues,
			input,
			serverOutput,
			clientOutput,
		} as AnyPatternMatch,
	};
}

/** Writes or takes the history entry for a commit. */
function writeHistoryEntry(input: {
	readonly href: string;
	readonly historyState: unknown;
	readonly historyEntry: HistoryEntryWrite;
}): Result<BrowserHistoryEntry, HistoryStateError> {
	const { historyEntry } = input;
	if (historyEntry.kind === "keep") {
		return createSuccessResult(historyEntry.entry);
	}
	if (historyEntry.kind === "write") {
		return writeBrowserHistoryEntry({
			href: input.href,
			placement: historyEntry.placement,
			userState: input.historyState,
			entryKey: createRandomId(),
		});
	}
	const read = readBrowserHistoryEntry();
	if (read.kind === "error") {
		return read;
	}
	const entry = read.value;
	if (historyEntry.kind === "boot") {
		return writeBrowserHistoryEntry({
			href: entry.href,
			placement: "replace-in-new-epoch",
			userState: entry.userState,
			entryKey: entry.entryKey ?? createRandomId(),
		});
	}
	return entry.entryKey === undefined
		? writeBrowserHistoryEntry({
				href: entry.href,
				placement: "replace",
				userState: entry.userState,
				entryKey: createRandomId(),
			})
		: read;
}

/** Releases queued outgoing client output resources whose replacement frame has committed. */
function drainPendingOutputReleases(
	ctx: ClientCtx,
	upToRevision: number,
): void {
	while (ctx.pendingOutputReleases.length > 0) {
		const next = ctx.pendingOutputReleases[0];
		if (next === undefined || next.revision > upToRevision) {
			break;
		}
		ctx.pendingOutputReleases.shift();
		next.release();
	}
}

/** Releases all queued outgoing client output resources during client teardown after unmount. */
export function releaseAllPendingOutputs(ctx: ClientCtx): void {
	const pending = ctx.pendingOutputReleases.splice(0);
	for (const entry of pending) {
		entry.release();
	}
}

/**
 * Applies scroll and focus for `revision` once after the renderer has mounted
 * or updated the frame, and releases outgoing output resources from prior
 * frames now that departing views have unmounted.
 */
export function markFrameCommitted(ctx: ClientCtx, revision: number): void {
	drainPendingOutputReleases(ctx, revision);
	const frame = ctx.state.getValue().frame;
	const scroll = ctx.scrollApplication;
	if (
		frame === undefined ||
		frame.revision !== revision ||
		frame.scrollIntent === undefined ||
		scroll.kind !== "pending" ||
		scroll.revision !== revision
	) {
		return;
	}
	ctx.scrollApplication = { kind: "applied", revision };
	const applied = applyScroll(frame.scrollIntent);
	if (applied.kind === "error") {
		reportFailure(ctx, "nav", applied.error);
		return;
	}
	if (frame.commitReason === "nav" || frame.commitReason === "popstate") {
		const focused = moveFocusAfterScroll(applied.value);
		if (focused.kind === "error") {
			reportFailure(ctx, "nav", focused.error);
		}
	}
}

/**
 * The one synchronous commit: write history, apply the head, document
 * attributes, and stylesheets, set the frame and let the renderer present it,
 * and publish the state. Sync renderers release outgoing outputs before return;
 * async renderers retain them until `markFrameCommitted(revision)` or unmount.
 */
export function commitFrame(
	ctx: ClientCtx,
	input: CommitInput,
): Result<Frame, CommitFailure> {
	const previous = ctx.state.getValue().frame;
	const written = writeHistoryEntry(input);
	if (written.kind === "error") {
		return createErrorResult({ stage: "commit", cause: written.error });
	}
	const entry = written.value;
	const { prepared } = input;
	if (input.documentUpdate === "apply") {
		const head = applyHead(prepared.head);
		if (head.kind === "error") {
			return createErrorResult({ stage: "document", cause: head.error });
		}
		const attrs = applyDocumentAttrs({
			previous:
				previous?.documentAttrs ??
				input.previousDocumentAttrs ??
				prepared.documentAttrs,
			next: prepared.documentAttrs,
		});
		if (attrs.kind === "error") {
			return createErrorResult({ stage: "document", cause: attrs.error });
		}
		// Each prepared stylesheet applies here, in the same task as the
		// renderer's DOM change below.
		const stylesheets = applyStylesheets(prepared.stylesheets);
		if (stylesheets.kind === "error") {
			return createErrorResult({
				stage: "document",
				cause: new Error(
					`The document has no prepared stylesheet for ${stylesheets.error.bundles.map((bundle) => JSON.stringify(bundle)).join(", ")}.`,
					{ cause: stylesheets.error },
				),
			});
		}
	}
	const entries = prepared.entries.map((routeEntry, index) => {
		const earlier = previous?.entries[index];
		return earlier === undefined
			? routeEntry
			: reuseEntry({ previous: earlier, next: routeEntry });
	});
	const clientOnlySearchParams = new Set<string>();
	for (const record of prepared.records) {
		for (const key of record.clientOnlySearchParams) {
			clientOnlySearchParams.add(key);
		}
	}
	const takesBrowserEntry =
		input.historyEntry.kind === "adopt" ||
		input.historyEntry.kind === "boot";
	const frame: Frame = {
		revision: ++ctx.frameRevision,
		href: takesBrowserEntry ? entry.href : input.href,
		historyState: takesBrowserEntry ? entry.userState : input.historyState,
		entryKey: entry.entryKey,
		entryPosition: entry.position,
		entryNavigationIndex: entry.navigationIndex,
		entries,
		error: prepared.error,
		head: prepared.head,
		documentAttrs: prepared.documentAttrs,
		stylesheets: prepared.stylesheets,
		commitReason: input.reason,
		preparedAt: prepared.preparedAt,
		readSequence: prepared.readSequence,
		records: prepared.records,
		serverFailure: prepared.serverFailure,
		clientOnlySearchParams,
		scrollIntent: input.scrollIntent,
	};
	type PublicationState =
		| { readonly kind: "pending"; readonly releaseNextOutputs: () => void }
		| { readonly kind: "applied" }
		| { readonly kind: "finished" };
	let publication: PublicationState = {
		kind: "pending",
		releaseNextOutputs: retainClientOutputs(entries),
	};
	function applyFrame(): void {
		if (publication.kind !== "pending") {
			return;
		}
		const pending = publication;
		publication = { kind: "applied" };
		const releasePreviousOutputs = ctx.releaseFrameOutputs;
		ctx.releaseFrameOutputs = pending.releaseNextOutputs;
		ctx.pendingOutputReleases.push({
			revision: frame.revision,
			release: releasePreviousOutputs,
		});
		ctx.scrollApplication =
			frame.scrollIntent === undefined
				? { kind: "unavailable" }
				: { kind: "pending", revision: frame.revision };
		const extraFields = input.beforePublishFn?.();
		updateState(ctx, (state) => {
			const lifecycle = input.stateFields.lifecycle ?? state.lifecycle;
			if (lifecycle === "pre-boot" || lifecycle === "booting") {
				throw new Error(
					"A boot commit must select its ready or failed lifecycle.",
				);
			}
			return {
				...state,
				...input.stateFields,
				...extraFields,
				lifecycle,
				frame,
			};
		});
	}
	function finishPublication(): void {
		const current = publication;
		publication = { kind: "finished" };
		if (
			current.kind === "applied" &&
			ctx.renderer.commitNotification !== "async"
		) {
			drainPendingOutputReleases(ctx, frame.revision);
		}
	}
	const present = ctx.renderer.presentFrame;
	const flushed = callWithResult(() =>
		present === undefined ? applyFrame() : present(applyFrame),
	);
	// History and document application precede renderer execution, so this frame
	// must become authoritative even when the renderer fails before calling apply.
	const applied = callWithResult(applyFrame);
	finishPublication();
	if (flushed.kind === "error" || applied.kind === "error") {
		return createErrorResult({
			stage: "document",
			cause:
				flushed.kind === "error"
					? flushed.error
					: applied.kind === "error"
						? applied.error
						: undefined,
		});
	}
	return createSuccessResult(frame);
}
