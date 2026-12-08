import * as Result from "effect/Result";
import { compareValuesForStructuralEquality } from "primitives-ts/value-comparison";
import type { DocumentAttrsPlan } from "../dom/document-attrs.ts";
import {
	applyDocumentAttrsPlan,
	planDocumentAttrs,
} from "../dom/document-attrs.ts";
import { moveFocusAfterScroll } from "../dom/focus.ts";
import type { HeadPlan } from "../dom/head.ts";
import { applyHeadPlan, planHead } from "../dom/head.ts";
import type { BrowserHistoryEntry, HistoryStateError } from "../dom/history.ts";
import {
	readBrowserHistoryEntry,
	writeBrowserHistoryEntry,
} from "../dom/history.ts";
import type { ScrollTarget } from "../dom/scroll.ts";
import { applyScroll } from "../dom/scroll.ts";
import type { StylesheetsPlan } from "../dom/stylesheets.ts";
import { applyStylesheetsPlan, planStylesheets } from "../dom/stylesheets.ts";
import type { AnyPatternMatch } from "../protocol/generated-types.ts";
import type { SearchObjectShape } from "../protocol/search.ts";
import type { DocumentAttrs } from "../protocol/wire.ts";
import { createRandomId } from "../random-id.ts";
import { retainClientOutputs } from "./client-output-resources.ts";
import type { CommittedFrame, CoreSlices, RouteEntry } from "./core-state.ts";
import type { ClientCtx } from "./ctx.ts";
import { reportFailure } from "./events.ts";
import type { PreparedPage } from "./prepare.ts";
import { getCoreState, updateState } from "./state.ts";
import { readDestination } from "./targets.ts";
import type { CommitReason } from "./types.ts";

export type CommitFailure =
	| {
			readonly stage: "commit";
			readonly cause: unknown;
	  }
	| {
			readonly stage: "document";
			/** False when pre-mutation document validation failed before history or DOM changed. */
			readonly historyWritten: boolean;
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
}): Result.Result<BrowserHistoryEntry, HistoryStateError> {
	const { historyEntry } = input;
	if (historyEntry.kind === "keep") {
		return Result.succeed(historyEntry.entry);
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
	if (Result.isFailure(read)) {
		return Result.fail(read.failure);
	}
	const entry = read.success;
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
	const frame = getCoreState(ctx).frame;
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
	if (Result.isFailure(applied)) {
		reportFailure(ctx, "nav", applied.failure);
		return;
	}
	if (frame.commitReason === "nav" || frame.commitReason === "popstate") {
		const focused = moveFocusAfterScroll(applied.success);
		if (Result.isFailure(focused)) {
			reportFailure(ctx, "nav", focused.failure);
		}
	}
}

/**
 * The one synchronous two-phase commit: first validate and plan head,
 * document attributes, and stylesheets with zero side effects; then write
 * history; then apply the pre-planned document changes, set the frame so the
 * renderer presents it, and publish the state. Sync renderers release outgoing
 * outputs before return; async renderers retain them until
 * `markFrameCommitted(revision)` or unmount.
 */
export function commitFrame(
	ctx: ClientCtx,
	input: CommitInput,
): Result.Result<CommittedFrame, CommitFailure> {
	const previous = getCoreState(ctx).frame;
	const { prepared } = input;
	// Phase 1: validate and plan document updates with zero history or DOM mutation.
	let documentPlan:
		| {
				readonly head: HeadPlan;
				readonly attrs: DocumentAttrsPlan;
				readonly stylesheets: StylesheetsPlan;
		  }
		| undefined;
	if (input.documentUpdate === "apply") {
		const head = planHead(prepared.head);
		if (Result.isFailure(head)) {
			return Result.fail({
				stage: "document",
				historyWritten: false,
				cause: head.failure,
			});
		}
		const attrs = planDocumentAttrs({
			previous:
				previous?.documentAttrs ??
				input.previousDocumentAttrs ??
				prepared.documentAttrs,
			next: prepared.documentAttrs,
		});
		if (Result.isFailure(attrs)) {
			return Result.fail({
				stage: "document",
				historyWritten: false,
				cause: attrs.failure,
			});
		}
		const stylesheets = planStylesheets(prepared.stylesheets);
		if (Result.isFailure(stylesheets)) {
			return Result.fail({
				stage: "document",
				historyWritten: false,
				cause: new Error(
					`The document has no prepared stylesheet for ${stylesheets.failure.bundles.map((bundle) => JSON.stringify(bundle)).join(", ")}.`,
					{ cause: stylesheets.failure },
				),
			});
		}
		documentPlan = {
			head: head.success,
			attrs: attrs.success,
			stylesheets: stylesheets.success,
		};
	}
	// Phase 2: write history before applying live DOM mutations so a rejected
	// history write leaves the document untouched and raw head scripts observe
	// the destination URL.
	const written = writeHistoryEntry(input);
	if (Result.isFailure(written)) {
		return Result.fail({ stage: "commit", cause: written.failure });
	}
	const entry = written.success;
	if (documentPlan !== undefined) {
		const head = applyHeadPlan(documentPlan.head);
		if (Result.isFailure(head)) {
			return Result.fail({
				stage: "document",
				historyWritten: true,
				cause: head.failure,
			});
		}
		const attrs = applyDocumentAttrsPlan(documentPlan.attrs);
		if (Result.isFailure(attrs)) {
			return Result.fail({
				stage: "document",
				historyWritten: true,
				cause: attrs.failure,
			});
		}
		// Each prepared stylesheet applies here, in the same task as the
		// renderer's DOM change below.
		applyStylesheetsPlan(documentPlan.stylesheets);
	}
	const entries = prepared.entries.map((routeEntry, index) => {
		const earlier = previous?.entries[index];
		return earlier === undefined
			? routeEntry
			: reuseEntry({ previous: earlier, next: routeEntry });
	});
	const clientOnlySearchShapes: Array<SearchObjectShape> = [];
	for (const record of prepared.records) {
		if (record.clientOnlySearchShape !== undefined) {
			clientOnlySearchShapes.push(record.clientOnlySearchShape);
		}
	}
	const takesBrowserEntry =
		input.historyEntry.kind === "adopt" ||
		input.historyEntry.kind === "boot";
	const href = takesBrowserEntry ? entry.href : input.href;
	const frame: CommittedFrame = {
		...prepared,
		destination: readDestination(new URL(href)),
		revision: ++ctx.frameRevision,
		href,
		historyState: takesBrowserEntry ? entry.userState : input.historyState,
		entryKey: entry.entryKey,
		entryPosition: entry.position,
		entryNavigationIndex: entry.navigationIndex,
		entries,
		commitReason: input.reason,
		clientOnlySearchShapes,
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
	const flushed = Result.try(() =>
		present === undefined ? applyFrame() : present(applyFrame),
	);
	// History and document application precede renderer execution, so this frame
	// must become authoritative even when the renderer fails before calling apply.
	const applied = Result.try(applyFrame);
	finishPublication();
	if (Result.isFailure(flushed) || Result.isFailure(applied)) {
		return Result.fail({
			stage: "document",
			historyWritten: true,
			cause: Result.isFailure(flushed)
				? flushed.failure
				: Result.isFailure(applied)
					? applied.failure
					: undefined,
		});
	}
	return Result.succeed(frame);
}
