import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";
import { DOM_EVENT_FOCUS } from "../../contract.ts";

/**
 * Registers a scoped `focus` listener on `input.window` that invokes
 * `input.onFocusFn` synchronously when the event fires. Closing the
 * surrounding `Scope` removes the DOM listener.
 */
export function onWindowFocus(input: {
	readonly window: Window;
	readonly onFocusFn: () => void;
	readonly onErrorFn?: (cause: unknown) => void;
}): Effect.Effect<void, never, Scope.Scope> {
	return Effect.acquireRelease(
		Effect.sync(() => {
			function handleFocus(): void {
				if (input.onErrorFn === undefined) {
					input.onFocusFn();
					return;
				}
				const called = Result.try(input.onFocusFn);
				if (Result.isFailure(called)) {
					input.onErrorFn(called.failure);
				}
			}
			input.window.addEventListener(DOM_EVENT_FOCUS, handleFocus);
			return handleFocus;
		}),
		(handleFocus) => {
			return Effect.sync(() => {
				input.window.removeEventListener(DOM_EVENT_FOCUS, handleFocus);
			});
		},
	).pipe(Effect.asVoid);
}

/**
 * Streams `focus` events from the supplied browser window without an initial
 * emission. Compose `Stream.debounce` when debounced delivery is needed.
 * Closing the stream's scope removes the DOM listener.
 */
export function windowFocusStream(input: {
	readonly window: Window;
}): Stream.Stream<void> {
	return Stream.callback<void>((queue) => {
		return onWindowFocus({
			window: input.window,
			onFocusFn: () => {
				Queue.offerUnsafe(queue, undefined);
			},
		});
	});
}
