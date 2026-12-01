import { getErrorMsg } from "primitives-ts/error-msgs";
import { resolveRedirectUrl } from "primitives-ts/http/redirects";
import { callWithResult } from "primitives-ts/results";
import { compareValuesForStructuralEquality } from "primitives-ts/value-comparison";
import {
	loadDocument,
	moveHistory,
	readBrowserHistoryEntry,
	recallScroll,
	rememberScroll,
	writeBrowserHistoryEntry,
	type BrowserHistoryEntry,
	type DocumentLoad,
} from "../dom/history.js";
import { createRandomId } from "../dom/random-id.js";
import {
	applyScroll,
	readScrollPosition,
	type ScrollTarget,
} from "../dom/scroll.js";
import {
	listStylesheetBundles,
	prepareStylesheets,
} from "../dom/stylesheets.js";
import type { ClientState, NavResult, NavSource } from "../protocol/results.js";
import type { BeforePageCommitCtx } from "../protocol/views.js";
import { reportBuildSkew } from "./build-skew.js";
import { getActiveCandidate, transitionNav } from "./candidate-slot.js";
import { retainClientOutputs } from "./client-output-resources.js";
import { commitFrame, type HistoryEntryWrite } from "./commit.js";
import type { Frame } from "./core-state.js";
import type {
	ArrivedEntryLocation,
	Candidate,
	CandidateRole,
	ClientCtx,
	DepartedEntryLocation,
	NavIntent,
	NavMachine,
} from "./ctx.js";
import { reloadDocument } from "./document-reload.js";
import { reportFailure } from "./events.js";
import {
	abandonAttempt,
	deriveRevalidationSlice,
	failAttempt,
	getFreshnessAttempt,
	retireDemand,
	satisfyDemand,
	transferAttempt,
} from "./freshness.js";
import {
	checkHasBeforeLeaveHooks,
	previewPage,
	runBeforeLeaveHooks,
	runPageCommit,
} from "./page-commit.js";
import {
	retirePreparationsAndOutputs,
	takePrefetchForNav,
} from "./prefetch.js";
import {
	rerunClientLoaders,
	startPreparation,
	type Preparation,
	type PreparationOutcome,
	type PreparedPage,
} from "./prepare.js";
import { findRetainedOutputs, retainOutputs } from "./retained-outputs.js";
import {
	applyFreshness,
	cancelActiveRevalidation,
	maybeStartAttempt,
	restartActiveRevalidation,
} from "./revalidation.js";
import { patchState, updateState } from "./state.js";
import {
	checkJavascriptUrl,
	checkNavigableOrigin,
	readDestination,
} from "./targets.js";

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
	| { readonly kind: "committed"; readonly frame: Frame }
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

// Starting candidates

function createCandidate(
	ctx: ClientCtx,
	input: {
		readonly role: CandidateRole;
		readonly intent: NavIntent;
		readonly observers: Array<(result: NavResult) => void>;
		readonly preparation: Preparation | undefined;
	},
): Candidate {
	const candidate: Candidate = {
		scope: ctx.scope.createChild(),
		role: input.role,
		intent: input.intent,
		generation: ctx.generation,
		preparation:
			input.preparation === undefined
				? { kind: "vacant" }
				: { kind: "owned", preparation: input.preparation },
		completion: { kind: "pending", observers: input.observers },
	};
	candidate.scope.addCleanup(() => {
		takePreparation(candidate)?.scope.dispose();
	});
	return candidate;
}

/** Projects the public `nav` state slice from the navigation machine, keeping identity when unchanged. */
function deriveNavSlice(input: {
	readonly machine: NavMachine;
	readonly current: ClientState["nav"];
}): ClientState["nav"] {
	const { machine, current } = input;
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
		endCandidate(candidate, { kind: "client-disposed" });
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
	void startCandidate(ctx, candidate);
}

/** Closes a candidate that a successor replaced. Its callers receive `superseded`. */
function endSuperseded(candidate: Candidate): void {
	endCandidate(candidate, { kind: "superseded" });
}

function endCandidate(candidate: Candidate, result: NavResult): void {
	const completion = candidate.completion;
	if (completion.kind === "ended") {
		return;
	}
	const accepted =
		completion.kind === "accepted" ? completion.result : result;
	candidate.completion = { kind: "ended", result: accepted };
	candidate.scope.dispose();
	settleObservers(completion.observers, accepted);
}

function acceptCandidate(candidate: Candidate, result: NavResult): void {
	const completion = candidate.completion;
	if (completion.kind !== "pending") {
		return;
	}
	candidate.completion = {
		kind: "accepted",
		result,
		observers: completion.observers,
	};
}

function settleObservers(
	observers: Array<(result: NavResult) => void>,
	result: NavResult,
): void {
	const pending = observers.splice(0);
	for (const observer of pending) {
		observer(result);
	}
}

/** Closes the occupant of the navigation slot when nothing replaces it. */
function vacateSlot(ctx: ClientCtx): void {
	const occupant = getActiveCandidate(ctx);
	ctx.navMachine = transitionNav(ctx.navMachine, { kind: "vacate" });
	if (occupant === undefined) {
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
	endSuperseded(occupant);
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

/**
 * Checks whether two same-pathname URLs differ exclusively in query parameters
 * that the committed frame explicitly declared as client-only.
 */
function checkOnlyClientOnlySearchChanged(input: {
	readonly currentUrl: URL;
	readonly nextUrl: URL;
	readonly clientOnlyKeys: ReadonlySet<string>;
}): boolean {
	if (
		input.clientOnlyKeys.size === 0 ||
		input.currentUrl.pathname !== input.nextUrl.pathname
	) {
		return false;
	}
	const allKeys = new Set<string>([
		...input.currentUrl.searchParams.keys(),
		...input.nextUrl.searchParams.keys(),
	]);
	for (const key of allKeys) {
		const leftValues = input.currentUrl.searchParams.getAll(key);
		const rightValues = input.nextUrl.searchParams.getAll(key);
		const sameValues =
			leftValues.length === rightValues.length &&
			leftValues.every((value, index) => value === rightValues[index]);
		if (!sameValues && !input.clientOnlyKeys.has(key)) {
			return false;
		}
	}
	return true;
}

function checkLocalNavigationEligible(input: {
	readonly frame: Frame;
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
			clientOnlyKeys: input.frame.clientOnlySearchParams,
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
	return intent.scrollToTop === false ? undefined : { x: 0, y: 0 };
}

// Navigating

/**
 * Starts or joins a navigation and resolves with its result. A navigation to
 * the committed destination (or one that changes only explicitly declared
 * client-only query parameters, unless `forceServerPreparation` is true)
 * commits synchronously without a server round trip.
 */
export function startNav(ctx: ClientCtx, input: NavInput): Promise<NavResult> {
	const lifecycle = ctx.state.getValue().lifecycle;
	const frame = ctx.state.getValue().frame;
	if (
		lifecycle !== "ready" ||
		frame === undefined ||
		ctx.navMachine.kind === "disposed"
	) {
		return Promise.resolve({ kind: "client-disposed" });
	}
	const parsed = callWithResult(
		() => new URL(input.href, window.location.href),
	);
	if (parsed.kind === "error") {
		return Promise.resolve({
			kind: "invalid-target",
			msg: `The href ${JSON.stringify(input.href)} is not a URL.`,
		});
	}
	const url = parsed.value;
	if (checkJavascriptUrl(url)) {
		return Promise.resolve({
			kind: "invalid-target",
			msg: "navigate does not accept a javascript: URL.",
		});
	}
	if (!checkNavigableOrigin(url)) {
		notifyNavStart(ctx, input.source);
		vacateSlot(ctx);
		const left = loadDocument(
			input.replace
				? { kind: "replace", href: url.href }
				: { kind: "push", href: url.href },
		);
		maybeStartAttempt(ctx);
		return Promise.resolve(
			left.kind === "ok"
				? { kind: "document-nav", href: url.href }
				: { kind: "failure", stage: "request", cause: left.error },
		);
	}
	const cloned = callWithResult(() => structuredClone(input.historyState));
	if (cloned.kind === "error") {
		return Promise.resolve({
			kind: "invalid-history-state",
			msg:
				getErrorMsg(cloned.error) ??
				"The history state cannot be cloned.",
		});
	}
	notifyNavStart(ctx, input.source);
	const intent: NavIntent = {
		href: url.href,
		historyState: cloned.value,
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
		return Promise.resolve(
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
		return new Promise((resolve) => {
			const completion = active.completion;
			if (completion.kind === "ended") {
				resolve(completion.result);
			} else {
				completion.observers.push(resolve);
			}
		});
	}
	return new Promise((resolve) => {
		const taken =
			input.read === "shared" &&
			active !== undefined &&
			checkSameDestination({
				left: url,
				right: new URL(active.intent.href),
			})
				? takePreparation(active)
				: undefined;
		activateCandidate(
			ctx,
			createCandidate(ctx, {
				role,
				intent,
				observers: [resolve],
				preparation: taken,
			}),
		);
	});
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
		left.skipWorkIndicator === right.skipWorkIndicator &&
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
): NavResult {
	const frame = ctx.state.getValue().frame;
	if (frame === undefined) {
		return { kind: "client-disposed" };
	}
	const { url, intent, role } = input;
	const position = readBrowserHistoryEntry();
	const sameEntry =
		position.kind === "ok" &&
		position.value.entryKey !== undefined &&
		position.value.entryKey === frame.entryKey;
	const currentUrl = new URL(frame.href);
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
		recordNavResult(ctx, { kind: "unchanged", href: frame.href });
		maybeStartAttempt(ctx);
		return { kind: "unchanged", href: frame.href };
	}
	if (role.kind !== "traversal" && frame.entryKey !== undefined) {
		rememberScroll(frame.entryKey, readScrollPosition());
	}
	const committed = commitFrame(ctx, {
		prepared: toPreparedPage(ctx, frame),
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
		}),
		stateFields: {
			nav: undefined,
			lastNavResult: { kind: "committed", href: intent.href },
		},
	});
	if (committed.kind === "error") {
		reloadDocument(ctx, committed.error.cause);
		return {
			kind: "failure",
			stage: committed.error.stage,
			cause: committed.error.cause,
		};
	}
	maybeStartAttempt(ctx);
	return { kind: "committed", href: committed.value.href };
}

export function toPreparedPage(ctx: ClientCtx, frame: Frame): PreparedPage {
	return {
		kind: "prepared",
		destination: readDestination(new URL(frame.href)),
		entries: frame.entries,
		error: frame.error,
		head: frame.head,
		documentAttrs: frame.documentAttrs,
		stylesheets: frame.stylesheets,
		readSequence: frame.readSequence,
		generation: ctx.generation,
		preparedAt: frame.preparedAt,
		historyState: frame.historyState,
		records: frame.records,
		serverFailure: frame.serverFailure,
	};
}

function recordNavResult(ctx: ClientCtx, result: NavResult): void {
	patchState(ctx, { lastNavResult: result });
}

// Popstate

function checkReturnedToDepartedEntry(input: {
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

/** Handles the browser's Back and Forward. */
export function handlePopstate(ctx: ClientCtx): void {
	const frame = ctx.state.getValue().frame;
	if (
		ctx.state.getValue().lifecycle !== "ready" ||
		frame === undefined ||
		ctx.navMachine.kind === "disposed"
	) {
		return;
	}
	const position = readBrowserHistoryEntry();
	if (position.kind === "error") {
		reloadDocument(ctx, position.error);
		return;
	}
	const arrived = position.value;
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
			occupant?.role.kind === "redirected-traversal"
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
			observers: [],
			preparation: undefined,
		}),
	);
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
	const restarted = createCandidate(ctx, {
		role: pending.role,
		intent: pending.intent,
		observers:
			pending.completion.kind === "ended"
				? []
				: pending.completion.observers.splice(0),
		preparation: undefined,
	});
	activateCandidate(ctx, restarted);
}

/**
 * Restarts an active navigation or revalidation so that its commit uses the
 * modules that a development update replaced.
 */
export function restartActiveCandidate(ctx: ClientCtx): void {
	if (getActiveCandidate(ctx) !== undefined) {
		restartPendingNav(ctx);
		return;
	}
	restartActiveRevalidation(ctx);
}

/** Closes the active navigation candidate when the client is disposed. */
export function closeActiveCandidate(ctx: ClientCtx): void {
	const occupant = getActiveCandidate(ctx);
	ctx.navMachine = transitionNav(ctx.navMachine, { kind: "dispose" });
	cancelActiveRevalidation(ctx);
	if (occupant === undefined) {
		return;
	}
	endCandidate(occupant, { kind: "client-disposed" });
}

// Running a candidate

async function startCandidate(
	ctx: ClientCtx,
	candidate: Candidate,
): Promise<void> {
	if (
		candidate.completion.kind === "ended" ||
		candidate.scope.signal.aborted
	) {
		return;
	}
	const end = await runCandidate(ctx, candidate);
	finishCandidate(ctx, candidate, end);
}

/** The preparation for a candidate's current URL: retained outputs, a taken prefetch, or a new read. */
async function obtainPreparationOutcome(
	ctx: ClientCtx,
	candidate: Candidate,
	url: URL,
): Promise<PreparationOutcome> {
	if (candidate.scope.signal.aborted) {
		return { kind: "aborted" };
	}
	const destination = readDestination(url);
	if (
		candidate.preparation.kind === "owned" &&
		candidate.preparation.preparation.destination === destination
	) {
		return candidate.preparation.preparation.outcome;
	}
	takePreparation(candidate)?.scope.dispose();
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
		candidate.scope.addCleanup(retainClientOutputs(retained.entries));
		taken?.preparation.scope.dispose();
		const stylesheets = prepareStylesheets(
			listStylesheetBundles(retained.stylesheets),
			candidate.scope,
		);
		await stylesheets.ready;
		if (candidate.scope.signal.aborted) {
			return { kind: "aborted" };
		}
		return { ...retained, stylesheets: stylesheets.stylesheets };
	}
	if (taken !== undefined) {
		candidate.preparation = {
			kind: "owned",
			preparation: taken.preparation,
		};
		if (candidate.scope.signal.aborted) {
			takePreparation(candidate)?.scope.dispose();
		}
		return taken.preparation.outcome;
	}
	const preparation = startPreparation(ctx, {
		url,
		requestKind: "nav",
		historyState: candidate.intent.historyState,
		mayPrestartLoaders: true,
	});
	candidate.preparation = { kind: "owned", preparation };
	if (candidate.scope.signal.aborted) {
		takePreparation(candidate)?.scope.dispose();
	}
	return preparation.outcome;
}

function leaveDocumentForCandidate(input: {
	readonly role: CandidateRole;
	readonly href: string;
	readonly buildSkew: boolean;
}): CandidateEnd {
	const left = loadDocument(
		selectDocumentLoad({ role: input.role, href: input.href }),
	);
	return left.kind === "ok"
		? { kind: "document-nav", href: input.href, buildSkew: input.buildSkew }
		: { kind: "failure", stage: "request", cause: left.error };
}

async function runCandidate(
	ctx: ClientCtx,
	candidate: Candidate,
): Promise<CandidateEnd> {
	// Pre-flight `beforeLeave` guards run before any server fetch starts.
	// Skip awaiting when no guard is registered so preparation starts synchronously.
	if (checkHasBeforeLeaveHooks(ctx)) {
		const leaveDecision = await runBeforeLeaveHooks(ctx, {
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
		let outcome = await obtainPreparationOutcome(ctx, candidate, url);
		if (candidate.scope.signal.aborted) {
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
			outcome = await rerunClientLoaders(ctx, {
				prepared: outcome,
				url,
				historyState: candidate.intent.historyState,
				scope: candidate.scope.createChild(),
			});
			if (candidate.scope.signal.aborted) {
				return { kind: "superseded" };
			}
		}
		switch (outcome.kind) {
			case "prepared":
				return acceptPrepared(ctx, candidate, outcome);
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
				reportBuildSkew(ctx, outcome.skew);
				retirePreparationsAndOutputs(ctx);
				return leaveDocumentForCandidate({
					role: candidate.role,
					href: url.href,
					buildSkew: true,
				});
			case "redirect": {
				const requestUrl = new URL(outcome.baseUrl.href);
				const fragmentStart = url.href.indexOf("#");
				if (fragmentStart !== -1) {
					requestUrl.hash = url.href.slice(fragmentStart);
				}
				const target = resolveRedirectUrl({
					location: outcome.location,
					requestUrl,
				});
				if (target.kind === "error") {
					return {
						kind: "failure",
						stage: "request",
						cause: target.error.cause,
					};
				}
				if (
					target.value.protocol !== "http:" &&
					target.value.protocol !== "https:"
				) {
					return {
						kind: "failure",
						stage: "request",
						cause: new Error(
							`A redirect named a non-HTTP target: ${target.value.href}`,
						),
					};
				}
				const role = candidate.role;
				if (!checkNavigableOrigin(target.value)) {
					return leaveDocumentForCandidate({
						role: selectRedirectedRole(role),
						href: target.value.href,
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
				takePreparation(candidate)?.scope.dispose();
				candidate.role = selectRedirectedRole(role);
				candidate.intent = {
					...candidate.intent,
					href: target.value.href,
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
}

async function acceptPrepared(
	ctx: ClientCtx,
	candidate: Candidate,
	prepared: PreparedPage,
): Promise<CandidateEnd> {
	const reason = selectCommitReason(candidate.role);
	const url = new URL(candidate.intent.href);
	const decision = await runPageCommit(ctx, {
		scope: candidate.scope,
		prepared,
		reason,
		next: previewPage({
			prepared,
			href: candidate.intent.href,
			historyState: candidate.intent.historyState,
			reason,
		}),
		commitNowFn: () => {
			if (
				candidate.scope.signal.aborted ||
				getActiveCandidate(ctx) !== candidate ||
				ctx.state.getValue().lifecycle !== "ready" ||
				prepared.generation !== ctx.generation
			) {
				return undefined;
			}
			const frame = ctx.state.getValue().frame;
			const role = candidate.role;
			const historyEntry = selectHistoryEntryWrite(role);
			if (historyEntry.kind === "adopt") {
				const position = readBrowserHistoryEntry();
				if (
					position.kind === "ok" &&
					readDestination(new URL(position.value.href)) !==
						readDestination(url)
				) {
					return undefined;
				}
			} else if (frame?.entryKey !== undefined) {
				rememberScroll(frame.entryKey, readScrollPosition());
			}
			const isNewDestination =
				frame === undefined ||
				readDestination(new URL(frame.href)) !== readDestination(url);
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
					lastNavResult: {
						kind: "committed",
						href: candidate.intent.href,
					},
				},
			});
			if (committed.kind === "ok") {
				acceptCandidate(candidate, {
					kind: "committed",
					href: committed.value.href,
				});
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
				reloadDocument(ctx, decision.cause);
			}
			return {
				kind: "failure",
				stage: decision.stage,
				cause: decision.cause,
			};
	}
}

function toNavResult(end: CandidateEnd): NavResult {
	switch (end.kind) {
		case "committed":
			return { kind: "committed", href: end.frame.href };
		case "superseded":
			return { kind: "superseded" };
		case "cancelled":
			return { kind: "cancelled" };
		case "document-nav":
			return { kind: "document-nav", href: end.href };
		case "failure":
			return { kind: "failure", stage: end.stage, cause: end.cause };
	}
}

type ReturnInitiation =
	| { readonly kind: "not-applicable" }
	| { readonly kind: "moving" }
	| { readonly kind: "settled" }
	| { readonly kind: "replaced-frame"; readonly frame: Frame }
	| { readonly kind: "failed"; readonly cause: unknown };

function finishCandidate(
	ctx: ClientCtx,
	candidate: Candidate,
	end: CandidateEnd,
): void {
	const completion = candidate.completion;
	if (completion.kind === "ended") {
		return;
	}
	const result =
		completion.kind === "accepted" ? completion.result : toNavResult(end);
	candidate.completion = { kind: "ended", result };
	candidate.scope.dispose();
	const role = candidate.role;
	const isTraversal =
		role.kind === "traversal" || role.kind === "redirected-traversal";
	const shouldRecordResult =
		end.kind === "cancelled" || end.kind === "failure";
	const wasActive = getActiveCandidate(ctx) === candidate;
	let returnOutcome: ReturnInitiation = { kind: "not-applicable" };
	if (wasActive) {
		if (end.kind === "cancelled" && isTraversal) {
			returnOutcome = initiateReturnToDepartedEntry(ctx, role);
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
				? result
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
	settleObservers(completion.observers, result);
	maybeStartAttempt(ctx);
}

function measureReturnDistance(
	role: Extract<
		CandidateRole,
		{ readonly kind: "traversal" | "redirected-traversal" }
	>,
): number | undefined {
	const { departed, arrived } = role;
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
	if (current.kind !== "ok" || current.value.entryKey !== arrived.entryKey) {
		return false;
	}
	if (arrived.navigationIndex !== undefined) {
		return (
			current.value.navigationIndex === arrived.navigationIndex &&
			readDestination(new URL(current.value.href)) ===
				readDestination(new URL(arrived.href))
		);
	}
	return current.value.href === arrived.href;
}

function initiateReturnToDepartedEntry(
	ctx: ClientCtx,
	role: Extract<
		CandidateRole,
		{ readonly kind: "traversal" | "redirected-traversal" }
	>,
): ReturnInitiation {
	const frame = ctx.state.getValue().frame;
	const distance = measureReturnDistance(role);
	if (distance !== undefined && checkBrowserAtArrivedEntry(role.arrived)) {
		const returning = transitionNav(ctx.navMachine, {
			kind: "return",
			departed: {
				entryKey: frame?.entryKey,
				position: role.departed.position,
				navigationIndex: role.departed.navigationIndex,
			},
		});
		ctx.navMachine = returning;
		const moved = moveHistory(distance);
		if (ctx.navMachine !== returning) {
			return { kind: "settled" };
		}
		if (moved.kind === "error") {
			ctx.navMachine = transitionNav(ctx.navMachine, { kind: "vacate" });
			return { kind: "failed", cause: moved.error };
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
	if (rewritten.kind === "error") {
		return { kind: "failed", cause: rewritten.error };
	}
	const entry = rewritten.value;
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
						failAttempt(facts, {
							kind: "failure",
							reason: "page",
							cause: end.frame.error.error,
						}),
					);
				}
				return;
			}
			applyFreshness(
				ctx,
				satisfyDemand(facts, { sequence: end.frame.readSequence }),
			);
			const leaf = end.frame.entries.at(-1)?.view?.staleTimeMillis;
			if (
				ctx.state.getValue().lifecycle === "ready" &&
				ctx.state.getValue().frame === end.frame &&
				candidate.generation === ctx.generation &&
				leaf !== undefined
			) {
				retainOutputs(ctx, {
					prepared: toPreparedPage(ctx, end.frame),
					ttlMillis: leaf,
				});
			}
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
			applyFreshness(ctx, retireDemand(facts, { kind: "cancelled" }));
			return;
		case "cancelled":
		case "failure":
			return;
	}
}

/**
 * Advances the generation: late results of older reads are discarded, reusable
 * page and query caches are retired, and any running revalidation is cancelled
 * so the caller's demand starts a fresh read.
 */
export function advanceGeneration(ctx: ClientCtx): void {
	ctx.generation += 1;
	ctx.queryCache.clear();
	ctx.sharedQueryFetches.clear();
	retirePreparationsAndOutputs(ctx);
	for (const run of Array.from(ctx.endpointRuns)) {
		if (run.endsWithGeneration) {
			run.interrupt("generation-retired");
		}
	}
	cancelActiveRevalidation(ctx, { abandonRunningAttempt: true });
}
