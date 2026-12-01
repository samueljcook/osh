import { callWithResultAsync, type Result } from "primitives-ts/results";
import type { CommitReason, PageState } from "../protocol/results.js";
import {
	CancelPageCommit,
	type BeforeLeaveFn,
	type BeforePageCommitCtx,
	type RendererNeutralViewDef,
} from "../protocol/views.js";
import type { CommitFailure } from "./commit.js";
import type { Frame } from "./core-state.js";
import type { ClientCtx } from "./ctx.js";
import type { PreparedPage } from "./prepare.js";
import { awaitWithAbort, type ClientScope } from "./runtime.js";

/*
Pre-flight `beforeLeave` guards run before any server fetch starts so unsaved
form confirmations and cancellation guards do not waste network requests.
Post-prepare `beforePageCommit` hooks and `commitPageFn` run concurrently after
preparation completes and decide how the swap commits.
*/

type PageCommitDecision =
	| { readonly kind: "committed"; readonly frame: Frame }
	| { readonly kind: "cancelled" }
	| { readonly kind: "superseded" }
	| {
			readonly kind: "failure";
			readonly stage: "commit" | "document";
			readonly cause: unknown;
	  };

export type BeforeLeaveDecision =
	| { readonly kind: "proceed" }
	| { readonly kind: "cancelled" }
	| { readonly kind: "superseded" }
	| { readonly kind: "failure"; readonly cause: unknown };

/** The page that a commit would produce, for hooks and `commitPageFn`. */
export function previewPage(input: {
	readonly prepared: PreparedPage;
	readonly href: string;
	readonly historyState: unknown;
	readonly reason: CommitReason;
}): PageState {
	return {
		href: input.href,
		historyState: input.historyState,
		matches: input.prepared.entries.map((entry) => entry.match),
		error: input.prepared.error?.error,
		commitReason: input.reason,
	};
}

/** Synchronously checks whether any pre-flight `beforeLeave` guards are active on the committed page. */
export function checkHasBeforeLeaveHooks(ctx: ClientCtx): boolean {
	if (ctx.publicState.getValue()?.page === undefined) {
		return false;
	}
	const frame = ctx.state.getValue().frame;
	if (frame === undefined) {
		return false;
	}
	if (ctx.options.beforeLeaveFn !== undefined) {
		return true;
	}
	return frame.entries.some((entry) => entry.view?.beforeLeave !== undefined);
}

/**
 * Runs application `beforeLeaveFn` and every currently committed view's
 * `beforeLeave` hook concurrently before preparation sends a network request.
 */
export async function runBeforeLeaveHooks(
	ctx: ClientCtx,
	input: {
		readonly scope: ClientScope;
		readonly reason: "nav" | "popstate";
		readonly destinationHref: string;
	},
): Promise<BeforeLeaveDecision> {
	const currentPage = ctx.publicState.getValue()?.page;
	const frame = ctx.state.getValue().frame;
	if (currentPage === undefined || frame === undefined) {
		return { kind: "proceed" };
	}
	const guards: Array<BeforeLeaveFn> = [];
	if (ctx.options.beforeLeaveFn !== undefined) {
		guards.push(ctx.options.beforeLeaveFn);
	}
	for (const entry of frame.entries) {
		if (entry.view?.beforeLeave !== undefined) {
			guards.push(entry.view.beforeLeave);
		}
	}
	if (guards.length === 0) {
		return { kind: "proceed" };
	}
	const guardScope = input.scope.createChild();
	const runAll = new Promise<HookDecision>((resolve) => {
		let state:
			| { readonly kind: "running"; readonly remaining: number }
			| { readonly kind: "decided" } = {
			kind: "running",
			remaining: guards.length,
		};
		function decide(decision: HookDecision): void {
			if (state.kind === "decided") {
				return;
			}
			state = { kind: "decided" };
			if (decision.kind !== "proceed") {
				guardScope.dispose();
			}
			resolve(decision);
		}
		for (const guard of guards) {
			void callWithResultAsync(() => {
				return guard({
					reason: input.reason,
					current: currentPage,
					destinationHref: input.destinationHref,
					signal: guardScope.signal,
				});
			}).then((result) => {
				if (state.kind === "decided") {
					return;
				}
				if (result.kind === "error") {
					decide({ kind: "failure", cause: result.error });
					return;
				}
				if (result.value === CancelPageCommit) {
					decide({ kind: "cancel" });
					return;
				}
				state = { kind: "running", remaining: state.remaining - 1 };
				if (state.remaining === 0) {
					decide({ kind: "proceed" });
				}
			});
		}
	});
	const waiting = await awaitWithAbort({
		signal: input.scope.signal,
		operationFn: () => runAll,
	});
	guardScope.dispose();
	if (input.scope.signal.aborted) {
		return { kind: "superseded" };
	}
	if (waiting.kind === "error") {
		return waiting.error.kind === "aborted"
			? { kind: "superseded" }
			: { kind: "failure", cause: waiting.error.cause };
	}
	if (waiting.value.kind === "cancel") {
		return { kind: "cancelled" };
	}
	if (waiting.value.kind === "failure") {
		return { kind: "failure", cause: waiting.value.cause };
	}
	return { kind: "proceed" };
}

type HookTarget = {
	readonly view: RendererNeutralViewDef;
	readonly presence: "leaving" | "arriving" | "staying";
};

function selectHookTargets(
	ctx: ClientCtx,
	prepared: PreparedPage,
): ReadonlyArray<HookTarget> {
	const current = ctx.state.getValue().frame?.entries ?? [];
	const next = prepared.entries;
	const targets: Array<HookTarget> = [];
	for (const [index, entry] of current.entries()) {
		if (entry.view?.beforePageCommit === undefined) {
			continue;
		}
		const staying = next[index]?.pattern === entry.pattern;
		targets.push({
			view: entry.view,
			presence: staying ? "staying" : "leaving",
		});
	}
	for (const [index, entry] of next.entries()) {
		if (entry.view?.beforePageCommit === undefined) {
			continue;
		}
		if (current[index]?.pattern === entry.pattern) {
			continue;
		}
		targets.push({ view: entry.view, presence: "arriving" });
	}
	return targets;
}

type HookDecision =
	| { readonly kind: "proceed" }
	| { readonly kind: "cancel" }
	| { readonly kind: "failure"; readonly cause: unknown };

function runHooks(
	ctx: ClientCtx,
	input: {
		readonly scope: ClientScope;
		readonly prepared: PreparedPage;
		readonly reason: BeforePageCommitCtx["reason"];
		readonly current: PageState;
		readonly next: PageState;
	},
): Promise<HookDecision> {
	const targets = selectHookTargets(ctx, input.prepared);
	if (targets.length === 0) {
		return Promise.resolve({ kind: "proceed" });
	}
	const hookScope = input.scope.createChild();
	return new Promise((resolve) => {
		let state:
			| { readonly kind: "running"; readonly remaining: number }
			| { readonly kind: "decided" } = {
			kind: "running",
			remaining: targets.length,
		};
		function decide(decision: HookDecision): void {
			if (state.kind === "decided") {
				return;
			}
			state = { kind: "decided" };
			if (decision.kind !== "proceed") {
				// The other hooks' signals abort.
				hookScope.dispose();
			}
			resolve(decision);
		}
		for (const { view, presence } of targets) {
			const hook = view.beforePageCommit;
			void callWithResultAsync(() => {
				return hook?.({
					reason: input.reason,
					presence,
					current: input.current,
					next: input.next,
					signal: hookScope.signal,
				});
			}).then((result) => {
				if (state.kind === "decided") {
					return;
				}
				if (result.kind === "error") {
					decide({ kind: "failure", cause: result.error });
					return;
				}
				if (result.value === CancelPageCommit) {
					decide({ kind: "cancel" });
					return;
				}
				state = { kind: "running", remaining: state.remaining - 1 };
				if (state.remaining === 0) {
					decide({ kind: "proceed" });
				}
			});
		}
	});
}

/**
 * Runs the hooks and `commitPageFn`, then commits. `commitNowFn` is the
 * synchronous commit section: it returns undefined when the operation has been
 * superseded and then does nothing.
 */
export async function runPageCommit(
	ctx: ClientCtx,
	input: {
		readonly scope: ClientScope;
		readonly prepared: PreparedPage;
		readonly reason: BeforePageCommitCtx["reason"];
		readonly next: PageState;
		readonly commitNowFn: () => Result<Frame, CommitFailure> | undefined;
	},
): Promise<PageCommitDecision> {
	const { scope } = input;
	const currentPage = ctx.publicState.getValue()?.page;
	if (currentPage !== undefined) {
		const waiting = await awaitWithAbort({
			signal: scope.signal,
			operationFn: () => {
				return runHooks(ctx, {
					scope,
					prepared: input.prepared,
					reason: input.reason,
					current: currentPage,
					next: input.next,
				});
			},
		});
		if (scope.signal.aborted) {
			return { kind: "superseded" };
		}
		if (waiting.kind === "error") {
			return waiting.error.kind === "aborted"
				? { kind: "superseded" }
				: {
						kind: "failure",
						stage: "commit",
						cause: waiting.error.cause,
					};
		}
		const hooks = waiting.value;
		if (hooks.kind === "cancel") {
			return { kind: "cancelled" };
		}
		if (hooks.kind === "failure") {
			return { kind: "failure", stage: "commit", cause: hooks.cause };
		}
	}
	function toDecision(
		committed: Result<Frame, CommitFailure> | undefined,
	): PageCommitDecision {
		if (committed === undefined) {
			return { kind: "superseded" };
		}
		return committed.kind === "ok"
			? { kind: "committed", frame: committed.value }
			: { kind: "failure", ...committed.error };
	}
	const commitPageFn = ctx.options.commitPageFn;
	if (commitPageFn === undefined || currentPage === undefined) {
		return toDecision(input.commitNowFn());
	}
	type CommitState =
		| { readonly kind: "waiting" }
		| { readonly kind: "committing" }
		| { readonly kind: "decided"; readonly decision: PageCommitDecision };
	let state: CommitState = { kind: "waiting" };
	const committed = Promise.withResolvers<void>();
	function commit(): void {
		if (state.kind !== "waiting" || scope.signal.aborted) {
			return;
		}
		state = { kind: "committing" };
		state = { kind: "decided", decision: toDecision(input.commitNowFn()) };
		committed.resolve();
	}
	function finish(decision: PageCommitDecision): PageCommitDecision {
		if (state.kind === "decided") {
			return state.decision;
		}
		state = { kind: "decided", decision };
		return decision;
	}
	const running = callWithResultAsync(() => {
		return commitPageFn({
			reason: input.reason,
			current: currentPage,
			next: input.next,
			commit,
			signal: scope.signal,
		});
	});
	// The operation is committed as soon as `commit()` has run, whatever the
	// returned promise does afterward, such as waiting for an animation to end.
	const settled = await awaitWithAbort({
		signal: scope.signal,
		operationFn: () =>
			Promise.race([running, committed.promise.then(() => undefined)]),
	});
	function getDecision(): PageCommitDecision | undefined {
		return state.kind === "decided" ? state.decision : undefined;
	}
	const decision = getDecision();
	if (decision !== undefined) {
		return decision;
	}
	if (scope.signal.aborted) {
		return finish({ kind: "superseded" });
	}
	if (settled.kind === "error") {
		return finish(
			settled.error.kind === "aborted"
				? { kind: "superseded" }
				: {
						kind: "failure",
						stage: "commit",
						cause: settled.error.cause,
					},
		);
	}
	const returned = await running;
	if (returned.kind === "error") {
		return finish({
			kind: "failure",
			stage: "commit",
			cause: returned.error,
		});
	}
	if (returned.value === CancelPageCommit) {
		return finish({ kind: "cancelled" });
	}
	return finish({
		kind: "failure",
		stage: "commit",
		cause: new Error(
			"commitPageFn settled without calling commit() or returning CancelPageCommit. When commit() runs later, such as in the callback of a view transition, commitPageFn must return a promise that settles after commit() has run.",
		),
	});
}
