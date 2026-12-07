import * as Data from "effect/Data";
import * as Effect from "effect/Effect";
import type * as Scope from "effect/Scope";

/** Failed `Request` construction or underlying `fetch` network error. */
export class FetchError extends Data.TaggedError("FetchError")<{
	/** Underlying error thrown while building the `Request` or executing `fetch`. */
	readonly cause: unknown;
}> {}

/** Function signature matching `globalThis.fetch` when called with a `Request`. */
export type FetchFn = (request: Request) => Promise<Response>;

/**
 * Constructs and sends a native `Request` with ordinary Fetch options, tying
 * request cancellation to Effect fiber interruption. Interrupting the fiber
 * aborts the request's `AbortSignal` and settles immediately even if the
 * underlying `fetch` promise never settles. HTTP error statuses succeed with
 * their `Response` value.
 */
export function fetchEffect(input: {
	readonly request: RequestInfo | URL;
	readonly options?: Omit<RequestInit, "signal">;
	readonly fetchFn?: FetchFn;
}): Effect.Effect<Response, FetchError> {
	return Effect.tryPromise({
		try: (signal) => {
			const request = new Request(input.request, {
				...input.options,
				signal,
			});
			return input.fetchFn !== undefined
				? input.fetchFn(request)
				: globalThis.fetch(request);
		},
		catch: (cause) => new FetchError({ cause }),
	});
}

/**
 * Sends a native `Request` with an `AbortSignal` that is bound to the
 * surrounding `Scope`. Closing the scope (including via fiber interruption
 * while reading the response body) aborts both in-flight request headers and
 * subsequent response-body reads such as `response.text()` or `response.body`.
 */
export function fetchScoped(input: {
	readonly request: RequestInfo | URL;
	readonly options?: Omit<RequestInit, "signal">;
	readonly fetchFn?: FetchFn;
}): Effect.Effect<Response, FetchError, Scope.Scope> {
	return Effect.gen(function* () {
		const controller = yield* Effect.acquireRelease(
			Effect.sync(() => new AbortController()),
			(owned) => {
				return Effect.sync(() => {
					owned.abort();
				});
			},
		);
		return yield* Effect.tryPromise({
			try: () => {
				const request = new Request(input.request, {
					...input.options,
					signal: controller.signal,
				});
				return input.fetchFn !== undefined
					? input.fetchFn(request)
					: globalThis.fetch(request);
			},
			catch: (cause) => new FetchError({ cause }),
		}).pipe(
			Effect.onInterrupt(() => {
				return Effect.sync(() => {
					controller.abort();
				});
			}),
		);
	});
}
