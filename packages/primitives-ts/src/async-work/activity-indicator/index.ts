import * as Clock from "effect/Clock";
import * as Data from "effect/Data";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as FiberHandle from "effect/FiberHandle";
import * as PubSub from "effect/PubSub";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";
import { MAX_TIMER_MILLIS } from "../../contract.ts";
import type { ActivitySource } from "./activity-tracker.ts";

export {
	createActivityTracker,
	type ActivitySource,
	type ActivityTracker,
} from "./activity-tracker.ts";

/** Invalid delay or minimum visible duration supplied to `createActivityIndicator`. */
export class ActivityIndicatorConfigError extends Data.TaggedError(
	"ActivityIndicatorConfigError",
)<{
	/** Which timing option (`show`, `hide`, or `minVisible`) failed validation. */
	readonly delay: "show" | "hide" | "minVisible";
	/** Invalid duration in milliseconds supplied by the caller. */
	readonly delayMillis: number;
}> {}

/** Activity changes immediately; visibility follows the configured delays. */
export type ActivityIndicatorState = {
	/** Whether at least one observed source reports active work. */
	readonly isActive: boolean;
	/** Whether the indicator is visible after applying show and hide delays. */
	readonly isVisible: boolean;
};

/** A scoped indicator observes activity sources without owning their work. */
export type ActivityIndicator = {
	/** Reads the current indicator state. */
	readonly getState: Effect.Effect<ActivityIndicatorState>;
	/** Reads the current indicator state synchronously. */
	readonly getStateSync: () => ActivityIndicatorState;
	/**
	 * Stream starting with the current state and emitting every subsequent
	 * distinct state transition until the indicator's scope closes.
	 */
	readonly changes: Stream.Stream<ActivityIndicatorState>;
};

type VisibilityState =
	| { readonly kind: "hidden" }
	| { readonly kind: "showing"; readonly token: number }
	| { readonly kind: "show-unconfirmed" }
	| { readonly kind: "visible"; readonly shownAtMillis: number }
	| {
			readonly kind: "hiding";
			readonly token: number;
			readonly shownAtMillis: number;
	  }
	| { readonly kind: "hide-unconfirmed"; readonly shownAtMillis: number };

type ActivityReading =
	| {
			readonly kind: "current";
			readonly isActive: boolean;
			readonly failures: ReadonlyArray<unknown>;
	  }
	| {
			readonly kind: "superseded";
			readonly failures: ReadonlyArray<unknown>;
	  };

function getIndicatorSnapshot(
	visibility: VisibilityState,
): ActivityIndicatorState {
	switch (visibility.kind) {
		case "hidden":
			return Object.freeze({ isActive: false, isVisible: false });
		case "showing":
		case "show-unconfirmed":
			return Object.freeze({ isActive: true, isVisible: false });
		case "visible":
			return Object.freeze({ isActive: true, isVisible: true });
		case "hiding":
		case "hide-unconfirmed":
			return Object.freeze({ isActive: false, isVisible: true });
	}
}

/**
 * Observes a fixed collection of activity sources using the ambient Effect
 * `Clock` and `Scope`. Continuous activity starts a show delay; once visible,
 * continuous inactivity hides the indicator only after both `hideDelayMillis`
 * since inactivity began and `minVisibleMillis` since the indicator became
 * visible have elapsed. Changes that retain the same active or inactive state
 * do not restart either delay. All three durations must be finite numbers from
 * zero through 2,147,483,647 milliseconds.
 *
 * Closing the surrounding `Scope` cancels any pending delay fiber, removes all
 * source subscriptions, resets the readable state to inactive and hidden
 * without a final notification, and closes the `changes` stream.
 */
export function createActivityIndicator(input: {
	readonly sources: ReadonlyArray<ActivitySource>;
	readonly showDelayMillis: number;
	readonly hideDelayMillis: number;
	readonly minVisibleMillis: number;
	readonly onChangeFn?: (state: ActivityIndicatorState) => void;
	readonly onSourceErrorFn: (cause: unknown) => void;
}): Effect.Effect<
	ActivityIndicator,
	ActivityIndicatorConfigError,
	Scope.Scope
> {
	return Effect.gen(function* () {
		for (const [delay, delayMillis] of [
			["show", input.showDelayMillis],
			["hide", input.hideDelayMillis],
			["minVisible", input.minVisibleMillis],
		] as const) {
			if (
				!Number.isFinite(delayMillis) ||
				delayMillis < 0 ||
				delayMillis > MAX_TIMER_MILLIS
			) {
				return yield* Effect.fail(
					new ActivityIndicatorConfigError({ delay, delayMillis }),
				);
			}
		}

		const clock = yield* Clock.Clock;
		const sources = [...new Set(input.sources)];
		const {
			showDelayMillis,
			hideDelayMillis,
			minVisibleMillis,
			onChangeFn,
			onSourceErrorFn,
		} = input;

		const timerHandle = yield* FiberHandle.make<void, never>();
		const runTimer = yield* FiberHandle.runtime(timerHandle)<never>();
		const pubsub = yield* Effect.acquireRelease(
			PubSub.unbounded<ActivityIndicatorState>({ replay: 1 }),
			(queue) => PubSub.shutdown(queue),
		);

		let disposed = false;
		let visibility: VisibilityState = { kind: "hidden" };
		let current = getIndicatorSnapshot(visibility);
		let activityRead:
			| { readonly kind: "idle" }
			| { readonly kind: "reading" } = { kind: "idle" };
		let nextToken = 0;

		PubSub.publishUnsafe(pubsub, current);

		function cancelTimer(): void {
			nextToken += 1;
			runTimer(Effect.void);
		}

		function publishState(next: ActivityIndicatorState): void {
			if (
				current.isActive !== next.isActive ||
				current.isVisible !== next.isVisible
			) {
				current = next;
				PubSub.publishUnsafe(pubsub, next);
				if (onChangeFn !== undefined) {
					const called = Result.try(() => {
						onChangeFn(next);
					});
					if (Result.isFailure(called)) {
						onSourceErrorFn(called.failure);
					}
				}
			}
		}

		function readActivity(): ActivityReading {
			const reading = { kind: "reading" } as const;
			activityRead = reading;
			const failures: Array<unknown> = [];
			for (const source of sources) {
				const count = Result.try(() => source.getActiveCount());
				if (Result.isFailure(count)) {
					failures.push(count.failure);
				}
				if (disposed || activityRead !== reading) {
					return { kind: "superseded", failures };
				}
				if (Result.isSuccess(count) && count.success > 0) {
					activityRead = { kind: "idle" };
					return { kind: "current", isActive: true, failures };
				}
			}
			activityRead = { kind: "idle" };
			return { kind: "current", isActive: false, failures };
		}

		function reportReadFailures(reading: ActivityReading): void {
			const reportingErrors: Array<unknown> = [];
			for (const failure of reading.failures) {
				const reported = Result.try(() => {
					onSourceErrorFn(failure);
				});
				if (Result.isFailure(reported)) {
					reportingErrors.push(reported.failure);
				}
			}
			if (reportingErrors.length > 0) {
				throw new AggregateError(
					reportingErrors,
					"The activity-indicator error handler failed.",
				);
			}
		}

		function scheduleShow(): void {
			nextToken += 1;
			const token = nextToken;
			const scheduled: VisibilityState = { kind: "showing", token };
			visibility = scheduled;
			const wait =
				showDelayMillis === 0
					? Effect.yieldNow
					: Effect.sleep(Duration.millis(showDelayMillis));
			runTimer(
				Effect.andThen(
					wait,
					Effect.sync(() => {
						if (disposed || visibility !== scheduled) {
							return;
						}
						visibility = { kind: "show-unconfirmed" };
						const reading = readActivity();
						if (reading.kind === "superseded") {
							reportReadFailures(reading);
							return;
						}
						visibility = reading.isActive
							? {
									kind: "visible",
									shownAtMillis:
										clock.currentTimeMillisUnsafe(),
								}
							: { kind: "hidden" };
						publishState(getIndicatorSnapshot(visibility));
						reportReadFailures(reading);
					}),
				),
			);
		}

		function scheduleHide(shownAtMillis: number): void {
			nextToken += 1;
			const token = nextToken;
			const scheduled: VisibilityState = {
				kind: "hiding",
				token,
				shownAtMillis,
			};
			visibility = scheduled;
			const elapsedMillis = Math.max(
				0,
				clock.currentTimeMillisUnsafe() - shownAtMillis,
			);
			const remainingMinVisibleMillis = Math.max(
				0,
				minVisibleMillis - elapsedMillis,
			);
			const delayMillis = Math.max(
				hideDelayMillis,
				remainingMinVisibleMillis,
			);
			const wait =
				delayMillis === 0
					? Effect.yieldNow
					: Effect.sleep(Duration.millis(delayMillis));
			runTimer(
				Effect.andThen(
					wait,
					Effect.sync(() => {
						if (disposed || visibility !== scheduled) {
							return;
						}
						visibility = {
							kind: "hide-unconfirmed",
							shownAtMillis,
						};
						const reading = readActivity();
						if (reading.kind === "superseded") {
							reportReadFailures(reading);
							return;
						}
						visibility = reading.isActive
							? { kind: "visible", shownAtMillis }
							: { kind: "hidden" };
						publishState(getIndicatorSnapshot(visibility));
						reportReadFailures(reading);
					}),
				),
			);
		}

		function reconcileActivity(): void {
			if (disposed) {
				return;
			}
			const reading = readActivity();
			if (reading.kind === "superseded") {
				reportReadFailures(reading);
				return;
			}
			const previous = visibility;
			switch (previous.kind) {
				case "hidden":
					if (reading.isActive) {
						scheduleShow();
					}
					break;
				case "showing":
					if (!reading.isActive) {
						cancelTimer();
						visibility = { kind: "hidden" };
					}
					break;
				case "visible":
					if (!reading.isActive) {
						scheduleHide(previous.shownAtMillis);
					}
					break;
				case "hiding":
					if (reading.isActive) {
						cancelTimer();
						visibility = {
							kind: "visible",
							shownAtMillis: previous.shownAtMillis,
						};
					}
					break;
				case "show-unconfirmed":
					visibility = reading.isActive
						? {
								kind: "visible",
								shownAtMillis: clock.currentTimeMillisUnsafe(),
							}
						: { kind: "hidden" };
					break;
				case "hide-unconfirmed":
					visibility = reading.isActive
						? {
								kind: "visible",
								shownAtMillis: previous.shownAtMillis,
							}
						: { kind: "hidden" };
					break;
			}
			if (visibility !== previous) {
				publishState(getIndicatorSnapshot(visibility));
			}
			reportReadFailures(reading);
		}

		yield* Effect.addFinalizer(() => {
			return Effect.sync(() => {
				disposed = true;
				visibility = { kind: "hidden" };
				current = getIndicatorSnapshot(visibility);
			});
		});

		for (const source of sources) {
			yield* Effect.acquireRelease(
				Effect.sync(() => source.subscribe(reconcileActivity)),
				(unsubscribe) => {
					return Effect.sync(() => {
						Result.try(unsubscribe);
					});
				},
			);
		}

		reconcileActivity();

		return {
			getState: Effect.sync(() => current),
			getStateSync: () => current,
			changes: Stream.fromPubSub(pubsub),
		};
	});
}
