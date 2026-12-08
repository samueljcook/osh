import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import { getErrorMsg } from "primitives-ts/error-msgs";
import { compareValuesForStructuralEquality } from "primitives-ts/value-comparison";
import type { DocumentLoad } from "../dom/history.ts";
import {
	loadDocument,
	readBrowserHistoryEntry,
	recallScroll,
	rememberScroll,
} from "../dom/history.ts";
import type { ScrollTarget } from "../dom/scroll.ts";
import { applyScroll, readScrollPosition } from "../dom/scroll.ts";
import {
	listStylesheetBundles,
	prepareStylesheets,
} from "../dom/stylesheets.ts";
import type { AnyPatternMatch } from "../protocol/generated-types.ts";
import {
	checkOnlyClientOnlySearchChanged,
	mergeSearchInput,
} from "../protocol/search.ts";
import { getActiveCandidate, transitionNav } from "./candidate-slot.ts";
import { retainClientOutputs } from "./client-output-resources.ts";
import type { HistoryEntryWrite } from "./commit.ts";
import { commitFrame } from "./commit.ts";
import type { CommittedFrame } from "./core-state.ts";
import type {
	Candidate,
	CandidateRole,
	ClientCtx,
	NavExit,
	NavIntent,
	NavMachine,
	UnsettledTraversal,
} from "./ctx.ts";
import { NavError, RevalidationError } from "./errors.ts";
import { markNavErrorReported, reportFailure } from "./events.ts";
import {
	abandonAttempt,
	deriveRevalidationSlice,
	failAttempt,
	getFreshnessAttempt,
	retireDemand,
	satisfyDemand,
	transferAttempt,
} from "./freshness.ts";
import type { ReturnInitiation } from "./nav-history.ts";
import {
	checkReturnedToDepartedEntry,
	initiateReturnToDepartedEntry,
} from "./nav-history.ts";
import {
	checkHasBeforeLeaveHooks,
	previewPage,
	runBeforeLeaveHooks,
	runPageCommit,
} from "./page-commit.ts";
import {
	holdExistingPrefetch,
	recordBuildSkewAndRetire,
	takePrefetchForNav,
} from "./prefetch.ts";
import type {
	Preparation,
	PreparationOutcome,
	PreparedPage,
} from "./prepare.ts";
import { rerunClientLoaders, startPreparation } from "./prepare.ts";
import {
	findRetainedOutputs,
	retainCommittedFrameOutputs,
} from "./retained-outputs.ts";
import {
	applyFreshness,
	cancelActiveRevalidation,
	maybeStartAttempt,
	reloadDocument,
} from "./revalidation.ts";
import {
	addSyncFinalizer,
	awaitExitDeferred,
	checkScopeClosed,
	closeScope,
} from "./runtime.ts";
import { getCoreState, patchState, updateState } from "./state.ts";
import {
	checkAllowedNavProtocol,
	checkNavigableOrigin,
	readDestination,
	resolveHttpRedirectUrl,
} from "./targets.ts";
import type { ClientState, NavResult, NavSource, PendingNav } from "./types.ts";
import type { BeforePageCommitCtx } from "./views.ts";

/*
Navigation machine: at most one navigation candidate occupies the slot, a new
candidate replaces the occupant before the occupant is closed, and only the
candidate that occupies the slot can commit. Revalidation runs independently in
`revalidation.ts` and does not occupy the navigation slot.
*/

const REDIRECT_LIMIT = 20;

/** A navigation that `navigate`, URL synchronization, or a redirect starts. */
export type NavInput = NavIntent & {
	readonly replace: boolean;
	readonly source: "navigate" | "redirect";
	readonly read: "shared" | "own";
};

type CandidateEnd =
	| { readonly kind: "committed"; readonly frame: CommittedFrame }
	| { readonly kind: "superseded" }
	| { readonly kind: "cancelled" }
	| {
			readonly kind: "document-nav";
			readonly href: string;
			readonly buildSkew: boolean;
	  }
	| {
			readonly kind: "failure";
			readonly stage: "request" | "modules" | "commit" | "document";
			readonly cause: unknown;
	  };

// Roles

function selectNavSource(role: CandidateRole): NavSource {
	switch (role.kind) {
		case "push":
		case "replace":
			return role.source;
		case "traversal":
			return "popstate";
		case "redirected-traversal":
			return "redirect";
	}
}

function selectCommitReason(
	role: CandidateRole,
): Exclude<BeforePageCommitCtx["reason"], "revalidation"> {
	switch (role.kind) {
		case "push":
		case "replace":
			return "nav";
		case "traversal":
		case "redirected-traversal":
			return "popstate";
	}
}

/** How a commit for the role writes history. */
function selectHistoryEntryWrite(role: CandidateRole): HistoryEntryWrite {
	switch (role.kind) {
		case "push":
			return { kind: "write", placement: "push" };
		case "replace":
		case "redirected-traversal":
			return { kind: "write", placement: "replace" };
		case "traversal":
			return { kind: "adopt" };
	}
}

function selectRedirectedRole(role: CandidateRole): CandidateRole {
	switch (role.kind) {
		case "push":
			return { kind: "push", source: "redirect" };
		case "replace":
			return { kind: "replace", source: "redirect" };
		case "traversal":
		case "redirected-traversal":
			return {
				kind: "redirected-traversal",
				departed: role.departed,
				arrived: role.arrived,
			};
	}
}

function readUnsettledTraversal(
	candidate: Candidate | undefined,
): UnsettledTraversal | undefined {
	if (candidate === undefined) {
		return undefined;
	}
	if (
		candidate.role.kind === "traversal" ||
		candidate.role.kind === "redirected-traversal"
	) {
		return {
			departed: candidate.role.departed,
			arrived: candidate.role.arrived,
		};
	}
	return candidate.unsettledTraversal;
}

function readActiveUnsettledTraversal(
	machine: NavMachine,
): UnsettledTraversal | undefined {
	if (machine.kind === "running") {
		return readUnsettledTraversal(machine.candidate);
	}
	if (machine.kind === "leaving-document") {
		return machine.unsettledTraversal;
	}
	return undefined;
}

// Starting candidates

function createCandidate(
	ctx: ClientCtx,
	input: {
		readonly role: CandidateRole;
		readonly intent: NavIntent;
		readonly waiter: Deferred.Deferred<NavExit> | undefined;
		readonly preparation: Preparation | undefined;
		readonly unsettledTraversal: UnsettledTraversal | undefined;
	},
): Candidate {
	const candidate: Candidate = {
		scope: Scope.forkUnsafe(ctx.scope, "sequential"),
		role: input.role,
		intent: input.intent,
		generation: ctx.generation,
		unsettledTraversal: input.unsettledTraversal,
		preparation:
			input.preparation === undefined
				? { kind: "vacant" }
				: { kind: "owned", preparation: input.preparation },
		completion: { kind: "pending", waiter: input.waiter },
	};
	addSyncFinalizer(candidate.scope, () => {
		const preparation = takePreparation(candidate);
		if (preparation !== undefined) {
			closeScope(preparation.scope);
		}
	});
	// Hold any existing prefetch for this destination across pre-flight
	// `beforeLeave` guards so that releasing link hover intent on click does
	// not discard a ready prefetch before navigation takes ownership of it.
	if (input.preparation === undefined) {
		const releaseExistingPrefetch = holdExistingPrefetch(
			ctx,
			readDestination(new URL(input.intent.href)),
		);
		if (releaseExistingPrefetch !== undefined) {
			addSyncFinalizer(candidate.scope, releaseExistingPrefetch);
		}
	}
	return candidate;
}

/** Projects the public `nav` state slice from the navigation machine, keeping identity when unchanged. */
function deriveNavSlice(input: {
	readonly machine: NavMachine;
	readonly current: ClientState["nav"];
}): ClientState["nav"] {
	const { machine, current } = input;
	if (machine.kind === "leaving-document") {
		const leaving = machine.nav;
		if (
			current !== undefined &&
			current.href === leaving.href &&
			current.source === leaving.source &&
			current.skipWorkIndicator === leaving.skipWorkIndicator
		) {
			return current;
		}
		return leaving;
	}
	if (machine.kind !== "running") {
		return undefined;
	}
	const source = selectNavSource(machine.candidate.role);
	const href = machine.candidate.intent.href;
	const skipWorkIndicator = machine.candidate.intent.skipWorkIndicator;
	if (
		current !== undefined &&
		current.href === href &&
		current.source === source &&
		current.skipWorkIndicator === skipWorkIndicator
	) {
		return current;
	}
	return { href, source, skipWorkIndicator };
}

/**
 * Puts a navigation candidate in the slot, replaces any prior navigation
 * candidate, cancels any active revalidation, and transfers any running
 * freshness attempt to the navigation.
 */
function activateCandidate(ctx: ClientCtx, candidate: Candidate): void {
	const previous = getActiveCandidate(ctx);
	ctx.navMachine = transitionNav(ctx.navMachine, {
		kind: "activate",
		candidate,
	});
	if (ctx.navMachine.kind === "disposed") {
		endCandidate(candidate, Exit.interrupt());
		return;
	}
	cancelActiveRevalidation(ctx);
	ctx.freshness = transferAttempt(ctx.freshness, "navigation");
	updateState(ctx, (state) => {
		const nextNav = deriveNavSlice({
			machine: ctx.navMachine,
			current: state.nav,
		});
		return nextNav === state.nav ? state : { ...state, nav: nextNav };
	});
	if (previous !== undefined) {
		endSuperseded(previous);
	}
	startCandidate(ctx, candidate);
}

/** Closes a candidate that a successor replaced. Its callers receive `superseded`. */
function endSuperseded(candidate: Candidate): void {
	endCandidate(candidate, Exit.succeed({ kind: "superseded" }));
}

function endCandidate(candidate: Candidate, exit: NavExit): void {
	const completion = candidate.completion;
	if (completion.kind === "ended") {
		return;
	}
	const accepted = completion.kind === "accepted" ? completion.exit : exit;
	candidate.completion = { kind: "ended", exit: accepted };
	closeScope(candidate.scope);
	if (completion.waiter !== undefined) {
		Deferred.doneUnsafe(completion.waiter, Effect.succeed(accepted));
	}
}

function acceptCandidate(candidate: Candidate, exit: NavExit): void {
	const completion = candidate.completion;
	if (completion.kind !== "pending") {
		return;
	}
	candidate.completion = {
		kind: "accepted",
		exit,
		waiter: completion.waiter,
	};
}

/** Closes the occupant of the navigation slot when nothing replaces it. */
function vacateSlot(
	ctx: ClientCtx,
	leaving?: {
		readonly nav: PendingNav;
		readonly unsettledTraversal: UnsettledTraversal;
	},
): void {
	const occupant = getActiveCandidate(ctx);
	const hadPendingNav =
		occupant !== undefined || ctx.navMachine.kind === "leaving-document";
	ctx.navMachine =
		leaving !== undefined
			? transitionNav(ctx.navMachine, {
					kind: "leave-document",
					nav: leaving.nav,
					unsettledTraversal: leaving.unsettledTraversal,
				})
			: transitionNav(ctx.navMachine, { kind: "vacate" });
	if (!hadPendingNav && leaving === undefined) {
		return;
	}
	const attempt = getFreshnessAttempt(ctx.freshness);
	if (attempt.phase === "running" && attempt.executor === "navigation") {
		ctx.freshness = abandonAttempt(ctx.freshness).facts;
	}
	updateState(ctx, (state) => {
		const nextNav = deriveNavSlice({
			machine: ctx.navMachine,
			current: state.nav,
		});
		const nextRevalidation = deriveRevalidationSlice({
			facts: ctx.freshness,
			current: state.revalidation,
		});
		return nextNav === state.nav && nextRevalidation === state.revalidation
			? state
			: { ...state, nav: nextNav, revalidation: nextRevalidation };
	});
	if (occupant !== undefined) {
		endSuperseded(occupant);
	}
}

function notifyNavStart(ctx: ClientCtx, source: NavSource): void {
	for (const listener of Array.from(ctx.navStartListeners)) {
		listener(source);
	}
}

// Targets and scroll

function checkSameDestination(input: {
	readonly left: URL;
	readonly right: URL;
}): boolean {
	return readDestination(input.left) === readDestination(input.right);
}

function checkLocalNavigationEligible(input: {
	readonly frame: CommittedFrame;
	readonly url: URL;
	readonly forceServerPreparation: boolean | undefined;
}): boolean {
	if (input.forceServerPreparation === true) {
		return false;
	}
	const currentUrl = new URL(input.frame.href);
	return (
		checkSameDestination({ left: input.url, right: currentUrl }) ||
		checkOnlyClientOnlySearchChanged({
			currentUrl,
			nextUrl: input.url,
			clientOnlySearchShapes: input.frame.clientOnlySearchShapes,
		})
	);
}

function selectDocumentLoad(input: {
	readonly role: CandidateRole;
	readonly href: string;
}): DocumentLoad {
	switch (input.role.kind) {
		case "push":
			return { kind: "push", href: input.href };
		case "replace":
		case "redirected-traversal":
			return { kind: "replace", href: input.href };
		case "traversal":
			return { kind: "reload" };
	}
}

function decideScrollIntent(input: {
	readonly intent: NavIntent;
	readonly url: URL;
	readonly restoreScroll: ScrollTarget | undefined;
	readonly isNewDestination: boolean;
	readonly preserveScrollByDefault?: boolean;
}): ScrollTarget | undefined {
	const { intent, url } = input;
	if (input.restoreScroll !== undefined) {
		return input.restoreScroll;
	}
	if (url.hash !== "" && intent.scrollToHash !== false) {
		return {
			hash: url.hash,
			scrollToTopIfMissing:
				input.isNewDestination && intent.scrollToTop !== false,
		};
	}
	if (input.preserveScrollByDefault) {
		return intent.scrollToTop === true ? { x: 0, y: 0 } : undefined;
	}
	return intent.scrollToTop === false ? undefined : { x: 0, y: 0 };
}

function exitToNavEffect(exit: NavExit): Effect.Effect<NavResult, NavError> {
	return Exit.match(exit, {
		onSuccess: Effect.succeed,
		onFailure: Effect.failCause,
	});
}

// Navigating

/**
 * Eagerly starts or joins a navigation and returns an Effect that awaits its
 * outcome. A navigation to the committed destination (or one that changes only
 * explicitly declared client-only query parameters, unless
 * `forceServerPreparation` is true) commits synchronously without a server
 * round trip.
 */
export function startNav(
	ctx: ClientCtx,
	input: NavInput,
): Effect.Effect<NavResult, NavError> {
	const coreState = getCoreState(ctx);
	const lifecycle = coreState.lifecycle;
	const frame = coreState.frame;
	if (
		lifecycle !== "ready" ||
		frame === undefined ||
		ctx.navMachine.kind === "disposed"
	) {
		return Effect.interrupt;
	}
	const parsed = Result.try(() => new URL(input.href, window.location.href));
	if (Result.isFailure(parsed)) {
		const msg = `The href ${JSON.stringify(input.href)} is not a URL.`;
		return Effect.fail(
			new NavError({ stage: "target", msg, cause: parsed.failure }),
		);
	}
	const url = parsed.success;
	if (!checkAllowedNavProtocol(url)) {
		const msg = `navigate does not accept a ${url.protocol} URL.`;
		return Effect.fail(
			new NavError({ stage: "target", msg, cause: new Error(msg) }),
		);
	}
	if (!checkNavigableOrigin(url)) {
		notifyNavStart(ctx, input.source);
		const unsettledTraversal = readActiveUnsettledTraversal(ctx.navMachine);
		const left = loadDocument(
			input.replace
				? { kind: "replace", href: url.href }
				: { kind: "push", href: url.href },
		);
		if (Result.isSuccess(left)) {
			if (unsettledTraversal !== undefined) {
				vacateSlot(ctx, {
					nav: {
						href: url.href,
						source: input.source,
						skipWorkIndicator: input.skipWorkIndicator,
					},
					unsettledTraversal,
				});
			} else {
				vacateSlot(ctx);
				maybeStartAttempt(ctx);
			}
			return Effect.succeed({ kind: "document-nav", href: url.href });
		}
		vacateSlot(ctx);
		maybeStartAttempt(ctx);
		return Effect.fail(
			new NavError({
				stage: "request",
				msg:
					getErrorMsg(left.failure) ??
					"The document navigation failed.",
				cause: left.failure,
			}),
		);
	}
	const cloned = Result.try(() => structuredClone(input.historyState));
	if (Result.isFailure(cloned)) {
		const msg =
			getErrorMsg(cloned.failure) ??
			"The history state cannot be cloned.";
		return Effect.fail(
			new NavError({
				stage: "history-state",
				msg,
				cause: cloned.failure,
			}),
		);
	}
	notifyNavStart(ctx, input.source);
	const intent: NavIntent = {
		href: url.href,
		historyState: cloned.success,
		scrollToTop: input.scrollToTop,
		scrollToHash: input.scrollToHash,
		skipWorkIndicator: input.skipWorkIndicator,
		forceServerPreparation: input.forceServerPreparation,
	};
	const role: CandidateRole = input.replace
		? { kind: "replace", source: input.source }
		: { kind: "push", source: input.source };
	const active = getActiveCandidate(ctx);
	if (
		input.source === "navigate" &&
		checkLocalNavigationEligible({
			frame,
			url,
			forceServerPreparation: input.forceServerPreparation,
		})
	) {
		return exitToNavEffect(
			commitToCommittedDestination(ctx, {
				url,
				intent,
				role,
				cancelRevalidation: false,
			}),
		);
	}
	if (
		input.read === "shared" &&
		active !== undefined &&
		active.role.kind === role.kind &&
		checkSameIntent({ left: active.intent, right: intent })
	) {
		const completion = active.completion;
		if (completion.kind === "ended") {
			return exitToNavEffect(completion.exit);
		}
		const waiter = (completion.waiter ??= Deferred.makeUnsafe<NavExit>());
		if (active.intent.skipWorkIndicator && !intent.skipWorkIndicator) {
			active.intent = { ...active.intent, skipWorkIndicator: false };
			updateState(ctx, (state) => {
				return {
					...state,
					nav: deriveNavSlice({
						machine: ctx.navMachine,
						current: state.nav,
					}),
				};
			});
		}
		return awaitExitDeferred(waiter);
	}
	const waiter = Deferred.makeUnsafe<NavExit>();
	const taken =
		input.read === "shared" &&
		active !== undefined &&
		checkSameDestination({ left: url, right: new URL(active.intent.href) })
			? takePreparation(active)
			: undefined;
	activateCandidate(
		ctx,
		createCandidate(ctx, {
			role,
			intent,
			waiter,
			preparation: taken,
			unsettledTraversal: readActiveUnsettledTraversal(ctx.navMachine),
		}),
	);
	return awaitExitDeferred(waiter);
}

function takePreparation(candidate: Candidate): Preparation | undefined {
	const ownership = candidate.preparation;
	candidate.preparation = { kind: "vacant" };
	return ownership.kind === "owned" ? ownership.preparation : undefined;
}

function checkSameIntent(input: {
	readonly left: NavIntent;
	readonly right: NavIntent;
}): boolean {
	const { left, right } = input;
	return (
		left.href === right.href &&
		left.scrollToTop === right.scrollToTop &&
		left.scrollToHash === right.scrollToHash &&
		left.forceServerPreparation === right.forceServerPreparation &&
		compareValuesForStructuralEquality({
			left: left.historyState,
			right: right.historyState,
		})
	);
}

function commitToCommittedDestination(
	ctx: ClientCtx,
	input: {
		readonly url: URL;
		readonly intent: NavIntent;
		readonly role: Extract<
			CandidateRole,
			{ readonly kind: "push" | "replace" | "traversal" }
		>;
		readonly cancelRevalidation: boolean;
	},
): NavExit {
	const frame = getCoreState(ctx).frame;
	if (frame === undefined) {
		return Exit.interrupt();
	}
	const { url, intent, role } = input;
	const position = readBrowserHistoryEntry();
	const sameEntry =
		Result.isSuccess(position) &&
		position.success.entryKey !== undefined &&
		position.success.entryKey === frame.entryKey;
	const currentUrl = new URL(frame.href);
	const isClientOnlySearchUpdate =
		!checkSameDestination({ left: url, right: currentUrl }) &&
		checkOnlyClientOnlySearchChanged({
			currentUrl,
			nextUrl: url,
			clientOnlySearchShapes: frame.clientOnlySearchShapes,
		});
	const isUnchanged =
		role.kind === "push" &&
		sameEntry &&
		currentUrl.search === url.search &&
		currentUrl.hash === url.hash &&
		compareValuesForStructuralEquality({
			left: frame.historyState,
			right: intent.historyState,
		});
	vacateSlot(ctx);
	if (input.cancelRevalidation) {
		cancelActiveRevalidation(ctx, { abandonRunningAttempt: true });
	}
	if (isUnchanged) {
		const scrollIntent = decideScrollIntent({
			intent,
			url,
			restoreScroll: undefined,
			isNewDestination: false,
		});
		if (scrollIntent !== undefined) {
			applyScroll(scrollIntent);
		}
		const unchangedExit: NavExit = Exit.succeed({
			kind: "unchanged",
			href: frame.href,
		});
		recordNavResult(ctx, unchangedExit);
		maybeStartAttempt(ctx);
		return unchangedExit;
	}
	if (role.kind !== "traversal" && frame.entryKey !== undefined) {
		rememberScroll(frame.entryKey, readScrollPosition());
	}
	const committedExit: NavExit = Exit.succeed({
		kind: "committed",
		href: intent.href,
	});
	const prepared = isClientOnlySearchUpdate
		? {
				...frame,
				entries: frame.entries.map((entry, index) => {
					const record = frame.records[index];
					if (record?.clientOnlySearchShape === undefined) {
						return entry;
					}
					const nextInput = mergeSearchInput({
						serverInput: record.searchInput,
						clientOnlySearchShape: record.clientOnlySearchShape,
						params: url.searchParams,
					});
					return {
						...entry,
						input: nextInput,
						match: {
							...entry.match,
							input: nextInput,
						} as AnyPatternMatch,
					};
				}),
			}
		: frame;
	const committed = commitFrame(ctx, {
		prepared,
		href: intent.href,
		historyState: intent.historyState,
		reason: selectCommitReason(role),
		documentUpdate: "skip",
		historyEntry: selectHistoryEntryWrite(role),
		scrollIntent: decideScrollIntent({
			intent,
			url,
			restoreScroll:
				role.kind === "traversal" ? role.restoreScroll : undefined,
			isNewDestination: false,
			preserveScrollByDefault: isClientOnlySearchUpdate,
		}),
		stateFields: {
			nav: undefined,
			lastNavResult: committedExit,
		},
	});
	if (Result.isFailure(committed)) {
		reloadDocument(ctx, committed.failure.cause);
		return Exit.fail(
			markNavErrorReported(
				new NavError({
					stage: committed.failure.stage,
					msg:
						getErrorMsg(committed.failure.cause) ??
						"The navigation could not commit.",
					cause: committed.failure.cause,
				}),
			),
		);
	}
	maybeStartAttempt(ctx);
	return Exit.succeed({ kind: "committed", href: committed.success.href });
}

function recordNavResult(ctx: ClientCtx, exit: NavExit): void {
	patchState(ctx, { lastNavResult: exit });
}

// Popstate

/** Handles the browser's Back and Forward. */
export function handlePopstate(ctx: ClientCtx): void {
	const coreState = getCoreState(ctx);
	const frame = coreState.frame;
	if (
		coreState.lifecycle !== "ready" ||
		frame === undefined ||
		ctx.navMachine.kind === "disposed"
	) {
		return;
	}
	const position = readBrowserHistoryEntry();
	if (Result.isFailure(position)) {
		reloadDocument(ctx, position.failure);
		return;
	}
	const arrived = position.success;
	if (ctx.navMachine.kind === "returning-history") {
		const returning = ctx.navMachine;
		ctx.navMachine = transitionNav(ctx.navMachine, { kind: "vacate" });
		if (
			checkReturnedToDepartedEntry({
				departed: returning.departed,
				arrived,
			})
		) {
			if (returning.phase === "awaiting-popstate") {
				maybeStartAttempt(ctx);
			}
			return;
		}
	}
	if (
		arrived.entryKey !== undefined &&
		arrived.entryKey === frame.entryKey &&
		arrived.href === frame.href
	) {
		const occupant = getActiveCandidate(ctx);
		if (
			occupant?.role.kind === "traversal" ||
			occupant?.role.kind === "redirected-traversal" ||
			ctx.navMachine.kind === "leaving-document"
		) {
			vacateSlot(ctx);
		}
		maybeStartAttempt(ctx);
		return;
	}
	notifyNavStart(ctx, "popstate");
	if (frame.entryKey !== undefined && frame.entryKey !== arrived.entryKey) {
		rememberScroll(frame.entryKey, readScrollPosition());
	}
	const url = new URL(arrived.href);
	const intent: NavIntent = {
		href: arrived.href,
		historyState: arrived.userState,
		scrollToTop: undefined,
		scrollToHash: undefined,
		skipWorkIndicator: false,
	};
	const role = {
		kind: "traversal",
		departed: {
			position: frame.entryPosition,
			navigationIndex: frame.entryNavigationIndex,
		},
		arrived: {
			href: arrived.href,
			entryKey: arrived.entryKey,
			position: arrived.position,
			navigationIndex: arrived.navigationIndex,
		},
		restoreScroll:
			arrived.entryKey === undefined
				? undefined
				: recallScroll(arrived.entryKey),
	} as const;
	if (
		checkLocalNavigationEligible({
			frame,
			url,
			forceServerPreparation: false,
		})
	) {
		commitToCommittedDestination(ctx, {
			url,
			intent,
			role,
			cancelRevalidation: true,
		});
		return;
	}
	activateCandidate(
		ctx,
		createCandidate(ctx, {
			role,
			intent,
			waiter: undefined,
			preparation: undefined,
			unsettledTraversal: undefined,
		}),
	);
}

/**
 * Reconciles client state when the browser restores this document from the
 * back-forward cache (`pageshow` with `event.persisted === true`). When the
 * restored entry matches the committed frame, the document stays untouched;
 * when the browser left this document during an unsettled traversal and
 * restored it at that different URL, this runs `handlePopstate` immediately.
 */
export function handlePageshow(
	ctx: ClientCtx,
	event: PageTransitionEvent,
): void {
	if (!event.persisted) {
		return;
	}
	const coreState = getCoreState(ctx);
	const frame = coreState.frame;
	if (
		coreState.lifecycle !== "ready" ||
		frame === undefined ||
		ctx.navMachine.kind === "disposed"
	) {
		return;
	}
	if (window.location.href !== frame.href) {
		handlePopstate(ctx);
		return;
	}
	if (ctx.navMachine.kind === "leaving-document") {
		vacateSlot(ctx);
		maybeStartAttempt(ctx);
	}
}

/**
 * Restarts the pending navigation with its role, intent, and callers so that
 * a new read replaces its current read.
 */
export function restartPendingNav(ctx: ClientCtx): void {
	const pending = getActiveCandidate(ctx);
	if (pending === undefined) {
		return;
	}
	const completion = pending.completion;
	const waiter = completion.kind === "ended" ? undefined : completion.waiter;
	if (completion.kind !== "ended") {
		completion.waiter = undefined;
	}
	const restarted = createCandidate(ctx, {
		role: pending.role,
		intent: pending.intent,
		waiter,
		preparation: undefined,
		unsettledTraversal: pending.unsettledTraversal,
	});
	activateCandidate(ctx, restarted);
}

/** Closes the active navigation candidate when the client is disposed. */
export function closeActiveCandidate(ctx: ClientCtx): void {
	const occupant = getActiveCandidate(ctx);
	ctx.navMachine = transitionNav(ctx.navMachine, { kind: "dispose" });
	cancelActiveRevalidation(ctx);
	if (occupant === undefined) {
		return;
	}
	endCandidate(occupant, Exit.interrupt());
}

// Running a candidate

function startCandidate(ctx: ClientCtx, candidate: Candidate): void {
	if (
		candidate.completion.kind === "ended" ||
		checkScopeClosed(candidate.scope)
	) {
		return;
	}
	ctx.runtime.forkInScope(candidate.scope, runCandidate(ctx, candidate), {
		onExit: (exit) => {
			const end: CandidateEnd = Exit.isSuccess(exit)
				? exit.value
				: Cause.hasInterruptsOnly(exit.cause)
					? { kind: "superseded" }
					: {
							kind: "failure",
							stage: "request",
							cause: Cause.squash(exit.cause),
						};
			finishCandidate(ctx, candidate, end);
		},
	});
}

/** The preparation for a candidate's current URL: retained outputs, a taken prefetch, or a new read. */
function obtainPreparationOutcome(
	ctx: ClientCtx,
	candidate: Candidate,
	url: URL,
): Effect.Effect<PreparationOutcome> {
	return Effect.gen(function* () {
		if (checkScopeClosed(candidate.scope)) {
			return { kind: "aborted" };
		}
		const destination = readDestination(url);
		if (
			candidate.preparation.kind === "owned" &&
			candidate.preparation.preparation.destination === destination
		) {
			return yield* candidate.preparation.preparation.outcome;
		}
		const stale = takePreparation(candidate);
		if (stale !== undefined) {
			closeScope(stale.scope);
		}
		const retained = findRetainedOutputs(ctx, destination);
		const taken = takePrefetchForNav(ctx, destination);
		const historyStateMatches =
			retained !== undefined &&
			compareValuesForStructuralEquality({
				left: retained.historyState,
				right: candidate.intent.historyState,
			});
		const canReuseRetainedWithRerun =
			retained !== undefined &&
			(historyStateMatches ||
				retained.records.length > 0 ||
				!retained.entries.some(
					(entry) => entry.view?.clientLoader !== undefined,
				));
		if (
			retained !== undefined &&
			canReuseRetainedWithRerun &&
			(taken === undefined ||
				retained.readSequence > taken.preparation.startSequence)
		) {
			addSyncFinalizer(
				candidate.scope,
				retainClientOutputs(retained.entries),
			);
			if (taken !== undefined) {
				closeScope(taken.preparation.scope);
			}
			const stylesheets = yield* Scope.provide(
				prepareStylesheets(listStylesheetBundles(retained.stylesheets)),
				candidate.scope,
			);
			yield* stylesheets.ready;
			if (checkScopeClosed(candidate.scope)) {
				return { kind: "aborted" };
			}
			return { ...retained, stylesheets: stylesheets.stylesheets };
		}
		if (taken !== undefined) {
			candidate.preparation = {
				kind: "owned",
				preparation: taken.preparation,
			};
			if (checkScopeClosed(candidate.scope)) {
				const owned = takePreparation(candidate);
				if (owned !== undefined) {
					closeScope(owned.scope);
				}
			}
			return yield* taken.preparation.outcome;
		}
		const preparation = startPreparation(ctx, {
			url,
			requestKind: "nav",
			historyState: candidate.intent.historyState,
			mayPrestartLoaders: true,
		});
		candidate.preparation = { kind: "owned", preparation };
		if (checkScopeClosed(candidate.scope)) {
			const owned = takePreparation(candidate);
			if (owned !== undefined) {
				closeScope(owned.scope);
			}
		}
		return yield* preparation.outcome;
	});
}

function leaveDocumentForCandidate(input: {
	readonly role: CandidateRole;
	readonly href: string;
	readonly buildSkew: boolean;
}): CandidateEnd {
	const left = loadDocument(
		selectDocumentLoad({ role: input.role, href: input.href }),
	);
	return Result.isSuccess(left)
		? { kind: "document-nav", href: input.href, buildSkew: input.buildSkew }
		: { kind: "failure", stage: "request", cause: left.failure };
}

const runCandidate = Effect.fnUntraced(function* (
	ctx: ClientCtx,
	candidate: Candidate,
): Effect.fn.Return<CandidateEnd> {
	// Pre-flight `beforeLeave` guards run before any server fetch starts.
	// Skip awaiting when no guard is registered so preparation starts synchronously.
	if (checkHasBeforeLeaveHooks(ctx)) {
		const leaveDecision = yield* runBeforeLeaveHooks(ctx, {
			scope: candidate.scope,
			reason: selectCommitReason(candidate.role),
			destinationHref: candidate.intent.href,
		});
		if (leaveDecision.kind === "cancelled") {
			return { kind: "cancelled" };
		}
		if (leaveDecision.kind === "superseded") {
			return { kind: "superseded" };
		}
		if (leaveDecision.kind === "failure") {
			return {
				kind: "failure",
				stage: "commit",
				cause: leaveDecision.cause,
			};
		}
	}

	let redirects = 0;
	for (;;) {
		const url = new URL(candidate.intent.href);
		let outcome = yield* obtainPreparationOutcome(ctx, candidate, url);
		if (checkScopeClosed(candidate.scope)) {
			return { kind: "superseded" };
		}
		if (
			outcome.kind === "prepared" &&
			!compareValuesForStructuralEquality({
				left: outcome.historyState,
				right: candidate.intent.historyState,
			}) &&
			outcome.entries.some(
				(entry) => entry.view?.clientLoader !== undefined,
			)
		) {
			const prepared = outcome;
			outcome = yield* rerunClientLoaders(ctx, {
				prepared,
				url,
				historyState: candidate.intent.historyState,
				scope: Scope.forkUnsafe(candidate.scope, "sequential"),
			});
			if (checkScopeClosed(candidate.scope)) {
				return { kind: "superseded" };
			}
		}
		switch (outcome.kind) {
			case "invalidated-prefetch": {
				const stale = takePreparation(candidate);
				if (stale !== undefined) {
					closeScope(stale.scope);
				}
				continue;
			}
			case "prepared":
				return yield* acceptPrepared(ctx, candidate, outcome);
			case "aborted":
				return { kind: "superseded" };
			case "failure":
				return {
					kind: "failure",
					stage: outcome.stage,
					cause: outcome.cause,
				};
			case "document":
				return leaveDocumentForCandidate({
					role: candidate.role,
					href: url.href,
					buildSkew: false,
				});
			case "build-skew":
				recordBuildSkewAndRetire(ctx, outcome.skew);
				return leaveDocumentForCandidate({
					role: candidate.role,
					href: url.href,
					buildSkew: true,
				});
			case "redirect": {
				const target = resolveHttpRedirectUrl({
					location: outcome.location,
					baseUrl: outcome.baseUrl,
					fragmentSourceHref: url.href,
				});
				if (Result.isFailure(target)) {
					return {
						kind: "failure",
						stage: "request",
						cause: target.failure,
					};
				}
				const role = candidate.role;
				if (!checkNavigableOrigin(target.success)) {
					return leaveDocumentForCandidate({
						role: selectRedirectedRole(role),
						href: target.success.href,
						buildSkew: false,
					});
				}
				redirects += 1;
				if (redirects > REDIRECT_LIMIT) {
					return {
						kind: "failure",
						stage: "request",
						cause: new Error(
							`More than ${REDIRECT_LIMIT} redirects.`,
						),
					};
				}
				const previousPreparation = takePreparation(candidate);
				if (previousPreparation !== undefined) {
					closeScope(previousPreparation.scope);
				}
				candidate.role = selectRedirectedRole(role);
				candidate.intent = {
					...candidate.intent,
					href: target.success.href,
				};
				updateState(ctx, (state) => {
					const nextNav = deriveNavSlice({
						machine: ctx.navMachine,
						current: state.nav,
					});
					return nextNav === state.nav
						? state
						: { ...state, nav: nextNav };
				});
			}
		}
	}
});

function acceptPrepared(
	ctx: ClientCtx,
	candidate: Candidate,
	prepared: PreparedPage,
): Effect.Effect<CandidateEnd> {
	return Effect.gen(function* () {
		const reason = selectCommitReason(candidate.role);
		const url = new URL(candidate.intent.href);
		const decision = yield* runPageCommit(ctx, {
			scope: candidate.scope,
			prepared,
			reason,
			next: previewPage({
				prepared,
				href: candidate.intent.href,
				historyEntryKey:
					candidate.role.kind === "push"
						? undefined
						: candidate.role.kind === "replace"
							? getCoreState(ctx).frame?.entryKey
							: candidate.role.arrived.entryKey,
				historyState: candidate.intent.historyState,
				reason,
			}),
			commitNowFn: () => {
				const coreState = getCoreState(ctx);
				if (
					checkScopeClosed(candidate.scope) ||
					getActiveCandidate(ctx) !== candidate ||
					coreState.lifecycle !== "ready" ||
					prepared.generation !== ctx.generation
				) {
					return undefined;
				}
				const frame = coreState.frame;
				const role = candidate.role;
				const historyEntry = selectHistoryEntryWrite(role);
				if (historyEntry.kind === "adopt") {
					const position = readBrowserHistoryEntry();
					if (
						Result.isSuccess(position) &&
						readDestination(new URL(position.success.href)) !==
							readDestination(url)
					) {
						return undefined;
					}
				} else if (frame?.entryKey !== undefined) {
					rememberScroll(frame.entryKey, readScrollPosition());
				}
				const isNewDestination =
					frame === undefined ||
					frame.destination !== readDestination(url);
				const committedExit: NavExit = Exit.succeed({
					kind: "committed",
					href: candidate.intent.href,
				});
				const committed = commitFrame(ctx, {
					prepared,
					beforePublishFn: () => {
						if (getActiveCandidate(ctx) === candidate) {
							ctx.navMachine = transitionNav(ctx.navMachine, {
								kind: "vacate",
							});
						}
					},
					href: candidate.intent.href,
					historyState: candidate.intent.historyState,
					reason,
					documentUpdate: "apply",
					historyEntry,
					scrollIntent: decideScrollIntent({
						intent: candidate.intent,
						url,
						restoreScroll:
							role.kind === "traversal"
								? role.restoreScroll
								: undefined,
						isNewDestination,
					}),
					stateFields: {
						nav: undefined,
						lastNavResult: committedExit,
					},
				});
				if (Result.isSuccess(committed)) {
					acceptCandidate(
						candidate,
						Exit.succeed({
							kind: "committed",
							href: committed.success.href,
						}),
					);
				}
				return committed;
			},
		});
		switch (decision.kind) {
			case "committed":
				return { kind: "committed", frame: decision.frame };
			case "cancelled":
				return { kind: "cancelled" };
			case "superseded":
				return { kind: "superseded" };
			case "failure":
				if (decision.stage === "document") {
					if (decision.historyWritten) {
						reloadDocument(ctx, decision.cause);
					} else {
						const historyEntry = selectHistoryEntryWrite(
							candidate.role,
						);
						if (historyEntry.kind === "write") {
							applyFreshness(
								ctx,
								retireDemand(
									ctx.freshness,
									Exit.fail(
										new RevalidationError({
											reason: "page",
											cause: decision.cause,
										}),
									),
								),
							);
							reportFailure(ctx, "nav", decision.cause);
							const loaded = loadDocument({
								kind: historyEntry.placement,
								href: candidate.intent.href,
							});
							if (Result.isFailure(loaded)) {
								reloadDocument(ctx, loaded.failure);
							}
						} else {
							reloadDocument(ctx, decision.cause);
						}
					}
				}
				return {
					kind: "failure",
					stage: decision.stage,
					cause: decision.cause,
				};
		}
	});
}

function toNavExit(end: CandidateEnd): NavExit {
	switch (end.kind) {
		case "committed":
			return Exit.succeed({ kind: "committed", href: end.frame.href });
		case "superseded":
			return Exit.succeed({ kind: "superseded" });
		case "cancelled":
			return Exit.succeed({ kind: "cancelled" });
		case "document-nav":
			return Exit.succeed({ kind: "document-nav", href: end.href });
		case "failure":
			return Exit.fail(
				markNavErrorReported(
					new NavError({
						stage: end.stage,
						msg: getErrorMsg(end.cause) ?? "The navigation failed.",
						cause: end.cause,
					}),
				),
			);
	}
}

function finishCandidate(
	ctx: ClientCtx,
	candidate: Candidate,
	end: CandidateEnd,
): void {
	const completion = candidate.completion;
	if (completion.kind === "ended") {
		return;
	}
	const exit =
		completion.kind === "accepted" ? completion.exit : toNavExit(end);
	candidate.completion = { kind: "ended", exit };
	closeScope(candidate.scope);
	const role = candidate.role;
	const isTraversal =
		role.kind === "traversal" || role.kind === "redirected-traversal";
	const unsettledTraversal = readUnsettledTraversal(candidate);
	const shouldRecordResult =
		end.kind === "cancelled" || end.kind === "failure";
	const wasActive = getActiveCandidate(ctx) === candidate;
	let returnOutcome: ReturnInitiation = { kind: "not-applicable" };
	if (wasActive) {
		const returnTraversal =
			end.kind === "cancelled"
				? unsettledTraversal
				: end.kind === "failure" &&
					  !isTraversal &&
					  end.stage !== "document"
					? candidate.unsettledTraversal
					: undefined;
		const leavingFromUnsettledTraversal =
			unsettledTraversal !== undefined &&
			(end.kind === "document-nav" ||
				(end.kind === "failure" &&
					(isTraversal || end.stage === "document")));
		if (returnTraversal !== undefined) {
			returnOutcome = initiateReturnToDepartedEntry(ctx, returnTraversal);
		} else if (leavingFromUnsettledTraversal) {
			ctx.navMachine = transitionNav(ctx.navMachine, {
				kind: "leave-document",
				nav: {
					href:
						end.kind === "document-nav"
							? end.href
							: candidate.intent.href,
					source: selectNavSource(candidate.role),
					skipWorkIndicator: candidate.intent.skipWorkIndicator,
				},
				unsettledTraversal,
			});
		} else {
			ctx.navMachine = transitionNav(ctx.navMachine, { kind: "vacate" });
		}
		const attempt = getFreshnessAttempt(ctx.freshness);
		if (
			(end.kind === "cancelled" ||
				end.kind === "failure" ||
				end.kind === "superseded") &&
			attempt.phase === "running" &&
			attempt.executor === "navigation"
		) {
			ctx.freshness = abandonAttempt(ctx.freshness).facts;
		}
	}
	if (wasActive || shouldRecordResult) {
		updateState(ctx, (state) => {
			const nextNav = deriveNavSlice({
				machine: ctx.navMachine,
				current: state.nav,
			});
			const nextLastNavResult = shouldRecordResult
				? exit
				: state.lastNavResult;
			const nextFrame =
				returnOutcome.kind === "replaced-frame" &&
				state.lifecycle === "ready" &&
				state.frame.revision === returnOutcome.frame.revision
					? returnOutcome.frame
					: state.frame;
			const nextRevalidation = deriveRevalidationSlice({
				facts: ctx.freshness,
				current: state.revalidation,
			});
			if (
				nextNav === state.nav &&
				nextLastNavResult === state.lastNavResult &&
				nextFrame === state.frame &&
				nextRevalidation === state.revalidation
			) {
				return state;
			}
			return state.lifecycle === "ready" && nextFrame !== undefined
				? {
						...state,
						frame: nextFrame,
						nav: nextNav,
						lastNavResult: nextLastNavResult,
						revalidation: nextRevalidation,
					}
				: {
						...state,
						nav: nextNav,
						lastNavResult: nextLastNavResult,
						revalidation: nextRevalidation,
					};
		});
	}
	if (returnOutcome.kind === "failed") {
		reloadDocument(ctx, returnOutcome.cause);
	}
	if (end.kind === "failure" && !isTraversal && end.stage !== "document") {
		reportFailure(ctx, "nav", end.cause);
	}
	settleFreshness(ctx, { candidate, end });
	if (end.kind === "failure" && isTraversal && end.stage !== "document") {
		reloadDocument(ctx, end.cause);
	}
	if (completion.waiter !== undefined) {
		Deferred.doneUnsafe(completion.waiter, Effect.succeed(exit));
	}
	maybeStartAttempt(ctx);
}

function settleFreshness(
	ctx: ClientCtx,
	input: { readonly candidate: Candidate; readonly end: CandidateEnd },
): void {
	const { candidate, end } = input;
	const facts = ctx.freshness;
	const attempt = getFreshnessAttempt(facts);
	switch (end.kind) {
		case "committed": {
			if (end.frame.error !== undefined) {
				if (attempt.phase === "running") {
					applyFreshness(
						ctx,
						failAttempt(
							facts,
							Exit.fail(
								new RevalidationError({
									reason: "page",
									cause: end.frame.error.error,
								}),
							),
						),
					);
				}
				return;
			}
			applyFreshness(
				ctx,
				satisfyDemand(facts, { sequence: end.frame.readSequence }),
			);
			retainCommittedFrameOutputs(ctx, {
				frame: end.frame,
				generation: candidate.generation,
			});
			return;
		}
		case "superseded":
			if (
				getActiveCandidate(ctx) === undefined &&
				ctx.activeRevalidation === undefined
			) {
				applyFreshness(ctx, abandonAttempt(facts));
			}
			return;
		case "document-nav":
			applyFreshness(
				ctx,
				retireDemand(facts, Exit.succeed({ kind: "cancelled" })),
			);
			return;
		case "cancelled":
		case "failure":
			return;
	}
}
