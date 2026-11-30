import { callWithResult } from "../results/index.ts";

type Registration =
	| { readonly kind: "cleanup"; readonly cleanupFn: () => unknown }
	| { readonly kind: "child"; readonly node: ScopeNode };

type Registrations = Map<symbol, Registration>;
type ParentRegistration = {
	readonly entries: Registrations;
	readonly key: symbol;
};

type ScopeNode = {
	readonly controller: AbortController;
	state:
		| {
				readonly kind: "open";
				readonly entries: Registrations;
				readonly parent: ParentRegistration | null;
		  }
		| { readonly kind: "disposing"; readonly entries: Registrations }
		| { readonly kind: "disposed" };
};

/** A resource scope owns cancellation and synchronous cleanup for a group of work. */
export type ResourceScope = {
	readonly signal: AbortSignal;
	/**
	 * Registers one synchronous cleanup and returns a function that removes that
	 * registration without running it. Repeated callbacks register independently.
	 * After disposal, the cleanup runs immediately, and this function throws the
	 * AggregateError that `dispose` would throw for it.
	 */
	readonly addCleanup: <ReturnValue>(
		cleanupFn: (() => ReturnValue) &
			(Extract<ReturnValue, PromiseLike<unknown>> extends never
				? unknown
				: never),
	) => () => void;
	/**
	 * Creates a child that inherits this scope's cleanup-error handler. Parent
	 * disposal disposes the child with the same reason. Child disposal detaches
	 * it without disposing its parent or siblings. A child created after parent
	 * disposal is already disposed.
	 */
	readonly createChild: () => ResourceScope;
	/**
	 * Aborts the signal and runs registered cleanups once in reverse order.
	 * Repeated disposal does nothing. When the cleanup-error handler throws,
	 * disposal runs every remaining cleanup and then throws an AggregateError.
	 */
	readonly dispose: (reason?: unknown) => void;
};

function throwReportingErrors(errors: Array<unknown>): void {
	if (errors.length > 0) {
		throw new AggregateError(
			errors,
			"One or more resource cleanups failed.",
		);
	}
}

/**
 * Creates a scope without starting work. Cleanup registered after disposal runs
 * immediately. Cleanup failures go to the supplied handler, and remaining
 * cleanups still run. The handler must be synchronous. If it throws, disposal
 * finishes cleanup and then throws an AggregateError with the values that the
 * handler threw as its `errors`, so a handler that rethrows its argument makes
 * disposal throw the cleanup failures.
 */
export function createResourceScope<ReportReturnValue>(input: {
	readonly onCleanupErrorFn: ((error: unknown) => ReportReturnValue) &
		(Extract<ReportReturnValue, PromiseLike<unknown>> extends never
			? unknown
			: never);
}): ResourceScope {
	const { onCleanupErrorFn } = input;

	function runCleanup(
		cleanupFn: () => unknown,
		reportingErrors: Array<unknown>,
	): void {
		const result = callWithResult(cleanupFn);
		if (result.kind === "error") {
			const reported = callWithResult(() =>
				onCleanupErrorFn(result.error),
			);
			if (reported.kind === "error") {
				reportingErrors.push(reported.error);
			}
		}
	}

	function dispose(root: ScopeNode, reason: unknown): void {
		const reportingErrors: Array<unknown> = [];
		const pending: Array<{
			node: ScopeNode;
			entries: Registrations;
			keys: Array<symbol>;
		}> = [];

		function begin(node: ScopeNode, reason: unknown): void {
			const current = node.state;
			if (current.kind !== "open") {
				return;
			}
			node.state = { kind: "disposing", entries: current.entries };
			current.parent?.entries.delete(current.parent.key);
			node.controller.abort(reason);
			pending.push({
				node,
				entries: current.entries,
				keys: [...current.entries.keys()],
			});
		}

		begin(root, reason);
		while (pending.length > 0) {
			const frame = pending[pending.length - 1]!;
			const key = frame.keys.pop();
			if (key === undefined) {
				frame.node.state = { kind: "disposed" };
				pending.pop();
				continue;
			}
			const entry = frame.entries.get(key);
			frame.entries.delete(key);
			if (entry?.kind === "child") {
				begin(entry.node, frame.node.controller.signal.reason);
			} else if (entry?.kind === "cleanup") {
				runCleanup(entry.cleanupFn, reportingErrors);
			}
		}
		throwReportingErrors(reportingErrors);
	}

	function createScope(node: ScopeNode): ResourceScope {
		return {
			signal: node.controller.signal,
			dispose: (reason) => dispose(node, reason),
			addCleanup(cleanupFn) {
				if (node.state.kind !== "open") {
					const reportingErrors: Array<unknown> = [];
					runCleanup(cleanupFn, reportingErrors);
					throwReportingErrors(reportingErrors);
					return () => undefined;
				}
				const key = Symbol();
				node.state.entries.set(key, { kind: "cleanup", cleanupFn });
				return () => {
					if (node.state.kind !== "disposed") {
						node.state.entries.delete(key);
					}
				};
			},
			createChild() {
				const controller = new AbortController();
				if (node.state.kind !== "open") {
					controller.abort(node.controller.signal.reason);
					return createScope({
						controller,
						state: { kind: "disposed" },
					});
				}
				const key = Symbol();
				const child: ScopeNode = {
					controller,
					state: {
						kind: "open",
						entries: new Map(),
						parent: { entries: node.state.entries, key },
					},
				};
				node.state.entries.set(key, { kind: "child", node: child });
				return createScope(child);
			},
		};
	}

	return createScope({
		controller: new AbortController(),
		state: { kind: "open", entries: new Map(), parent: null },
	});
}
