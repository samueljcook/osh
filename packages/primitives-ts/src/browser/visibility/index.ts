import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";
import { DOM_EVENT_VISIBILITY_CHANGE } from "../../contract.ts";

/**
 * Registers a scoped `visibilitychange` listener on `input.document` that
 * invokes `input.onVisibilityChangeFn` synchronously with the document's
 * current `visibilityState`. Closing the surrounding `Scope` removes the DOM
 * listener.
 */
export function onDocumentVisibilityChange(input: {
	readonly document: Document;
	readonly onVisibilityChangeFn: (state: DocumentVisibilityState) => void;
	readonly onErrorFn?: (cause: unknown) => void;
}): Effect.Effect<void, never, Scope.Scope> {
	return Effect.acquireRelease(
		Effect.sync(() => {
			function handleVisibilityChange(): void {
				const state = input.document.visibilityState;
				if (input.onErrorFn === undefined) {
					input.onVisibilityChangeFn(state);
					return;
				}
				const called = Result.try(() => {
					input.onVisibilityChangeFn(state);
				});
				if (Result.isFailure(called)) {
					input.onErrorFn(called.failure);
				}
			}
			input.document.addEventListener(
				DOM_EVENT_VISIBILITY_CHANGE,
				handleVisibilityChange,
			);
			return handleVisibilityChange;
		}),
		(handleVisibilityChange) => {
			return Effect.sync(() => {
				input.document.removeEventListener(
					DOM_EVENT_VISIBILITY_CHANGE,
					handleVisibilityChange,
				);
			});
		},
	).pipe(Effect.asVoid);
}

/**
 * Streams `visibilityState` values whenever `visibilitychange` fires on the
 * supplied browser document, without an initial emission. Each emission
 * captures `document.visibilityState` at event dispatch time. Compose
 * `Stream.debounce` when debounced delivery is needed. Closing the stream's
 * scope removes the DOM listener.
 */
export function documentVisibilityStream(input: {
	readonly document: Document;
}): Stream.Stream<DocumentVisibilityState> {
	return Stream.callback<DocumentVisibilityState>((queue) => {
		return onDocumentVisibilityChange({
			document: input.document,
			onVisibilityChangeFn: (state) => {
				Queue.offerUnsafe(queue, state);
			},
		});
	});
}
