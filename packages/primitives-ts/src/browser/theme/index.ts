import * as Data from "effect/Data";
import * as Effect from "effect/Effect";
import * as PubSub from "effect/PubSub";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";
import {
	DOM_EVENT_CHANGE,
	DOM_EVENT_PAGESHOW,
	DOM_EVENT_STORAGE,
	THEME_DARK_MEDIA_QUERY,
	THEME_PREFERENCE_DARK,
	THEME_PREFERENCE_LIGHT,
	THEME_PREFERENCE_SYSTEM,
} from "../../contract.ts";

/** The stored selection; `system` follows the browser's preferred color scheme. */
export type ThemePreference = "light" | "dark" | "system";

/** The selected preference and the light/dark value applied to the document. */
export type ThemeState = {
	/** User-selected theme preference (`light`, `dark`, or `system`). */
	readonly preference: ThemePreference;
	/** Effective light or dark theme applied to the document root. */
	readonly resolvedTheme: "light" | "dark";
};

/** Use identical configuration for the pre-paint script and browser installation. */
export type ThemeConfig = {
	/** `localStorage` key used to persist the theme preference. */
	readonly storageKey: string;
	/** The preference to use when storage has no valid selection or cannot be read initially. */
	readonly defaultPreference: ThemePreference;
};

/** A failed browser-storage operation retains its original cause. */
export class ThemeStorageError extends Data.TaggedError("ThemeStorageError")<{
	/** Storage operation (`read` or `write`) that threw. */
	readonly operation: "read" | "write";
	/** Underlying error thrown by `localStorage`. */
	readonly cause: unknown;
}> {}

/** Rejects installing a second theme owner on the same browser window. */
export class ThemeAlreadyInstalledError extends Data.TaggedError(
	"ThemeAlreadyInstalledError",
)<{}> {}

/** Browser API setup failed while installing theme management. */
export class ThemeBrowserError extends Data.TaggedError("ThemeBrowserError")<{
	/** Underlying error thrown by the browser DOM or media-query API. */
	readonly cause: unknown;
}> {}

/** Rejects mutating a theme controller after its installation scope has closed. */
export class ThemeDisposedError extends Data.TaggedError(
	"ThemeDisposedError",
)<{}> {}

/** Installation rejects a second owner of the same window's root theme classes. */
export type ThemeInstallError = ThemeAlreadyInstalledError | ThemeBrowserError;

/** One scoped installation owns the document's theme state and its browser listeners. */
export type ThemeController = {
	/** Reads the current theme state. */
	readonly getState: Effect.Effect<ThemeState>;
	/** Reads the current theme state synchronously. */
	readonly getStateSync: () => ThemeState;
	/**
	 * Applies the preference immediately even if persistence fails. A
	 * `ThemeStorageError` means the document updated but `localStorage` did not
	 * persist the selection. Fails with `ThemeDisposedError` after the
	 * installation scope closes.
	 */
	readonly setPreference: (
		preference: ThemePreference,
	) => Effect.Effect<void, ThemeStorageError | ThemeDisposedError>;
	/**
	 * Stream starting with the current theme state and emitting every
	 * subsequent distinct state transition until the installation scope closes.
	 */
	readonly changes: Stream.Stream<ThemeState>;
};

const THEME_CLASSES = [
	THEME_PREFERENCE_LIGHT,
	THEME_PREFERENCE_DARK,
	THEME_PREFERENCE_SYSTEM,
] as const;
const installedWindows = new WeakSet<Window>();

/** Returns the next selection in the system, light, dark, system cycle. */
export function getNextThemePreference(
	preference: ThemePreference,
): ThemePreference {
	switch (preference) {
		case THEME_PREFERENCE_SYSTEM:
			return THEME_PREFERENCE_LIGHT;
		case THEME_PREFERENCE_LIGHT:
			return THEME_PREFERENCE_DARK;
		case THEME_PREFERENCE_DARK:
			return THEME_PREFERENCE_SYSTEM;
	}
}

function parseStoredPreference(
	value: string | null,
): ThemePreference | undefined {
	return value === THEME_PREFERENCE_LIGHT ||
		value === THEME_PREFERENCE_DARK ||
		value === THEME_PREFERENCE_SYSTEM
		? value
		: undefined;
}

/**
 * Installs scoped light/dark/system theme management on the supplied window.
 * The root element receives `light` or `dark`, plus `system` when that
 * preference is selected. Other classes are preserved; applications supply
 * their own CSS.
 *
 * Only the preference is stored. System changes, storage events, and page
 * restoration resolve the current theme without persisting derived state.
 * Storage events re-read the current stored value rather than applying stale
 * event payloads. Failed automatic reads retain the current preference and go
 * to `onStorageErrorFn`; an initial failed read uses `defaultPreference` and
 * is reported. Closing the surrounding `Scope` removes all listeners and ends
 * active `changes` streams while leaving the last applied classes and stored
 * preference intact.
 *
 * Imports perform no browser work. Insert the matching pre-paint script before
 * stylesheets to apply the theme before this runtime module loads.
 */
export function installTheme(input: {
	readonly window: Window;
	readonly config: ThemeConfig;
	readonly onStorageErrorFn: (error: ThemeStorageError) => void;
}): Effect.Effect<ThemeController, ThemeInstallError, Scope.Scope> {
	return Effect.gen(function* () {
		const { window: targetWindow, onStorageErrorFn } = input;
		if (installedWindows.has(targetWindow)) {
			return yield* Effect.fail(new ThemeAlreadyInstalledError());
		}
		const { storageKey, defaultPreference } = input.config;

		function readPreference(): Result.Result<
			ThemePreference,
			ThemeStorageError
		> {
			return Result.try({
				try: () => {
					return (
						parseStoredPreference(
							targetWindow.localStorage.getItem(storageKey),
						) ?? defaultPreference
					);
				},
				catch: (cause) =>
					new ThemeStorageError({ operation: "read", cause }),
			});
		}

		let disposed = false;
		yield* Effect.acquireRelease(
			Effect.sync(() => {
				installedWindows.add(targetWindow);
			}),
			() => {
				return Effect.sync(() => {
					disposed = true;
					installedWindows.delete(targetWindow);
				});
			},
		);

		const pubsub = yield* Effect.acquireRelease(
			PubSub.unbounded<ThemeState>({ replay: 1 }),
			(queue) => PubSub.shutdown(queue),
		);

		const mediaQuery = yield* Effect.try({
			try: () => targetWindow.matchMedia(THEME_DARK_MEDIA_QUERY),
			catch: (cause) => new ThemeBrowserError({ cause }),
		});

		function resolveState(preference: ThemePreference): ThemeState {
			return Object.freeze({
				preference,
				resolvedTheme:
					preference === THEME_PREFERENCE_SYSTEM
						? mediaQuery.matches
							? THEME_PREFERENCE_DARK
							: THEME_PREFERENCE_LIGHT
						: preference,
			});
		}

		function applyClasses(state: ThemeState): void {
			const classes = targetWindow.document.documentElement.classList;
			classes.remove(...THEME_CLASSES);
			classes.add(state.preference);
			if (state.preference === THEME_PREFERENCE_SYSTEM) {
				classes.add(state.resolvedTheme);
			}
		}

		const initialPreference = readPreference();
		let current: ThemeState = yield* Effect.try({
			try: () => {
				const initial = resolveState(
					Result.isSuccess(initialPreference)
						? initialPreference.success
						: defaultPreference,
				);
				applyClasses(initial);
				PubSub.publishUnsafe(pubsub, initial);
				return initial;
			},
			catch: (cause) => new ThemeBrowserError({ cause }),
		});

		function publishState(next: ThemeState): void {
			if (
				current.preference !== next.preference ||
				current.resolvedTheme !== next.resolvedTheme
			) {
				current = next;
				PubSub.publishUnsafe(pubsub, next);
			}
		}

		function applyPreference(preference: ThemePreference): void {
			const next = resolveState(preference);
			applyClasses(next);
			publishState(next);
		}

		function refreshStoredPreference(): void {
			if (disposed) {
				return;
			}
			const preference = readPreference();
			if (Result.isFailure(preference)) {
				applyPreference(current.preference);
				onStorageErrorFn(preference.failure);
			} else {
				applyPreference(preference.success);
			}
		}

		function handleSystemChange(): void {
			if (!disposed && current.preference === THEME_PREFERENCE_SYSTEM) {
				applyPreference(THEME_PREFERENCE_SYSTEM);
			}
		}

		function handleStorage(event: StorageEvent): void {
			if (disposed || (event.key !== null && event.key !== storageKey)) {
				return;
			}
			const storage = Result.try({
				try: () => targetWindow.localStorage,
				catch: (cause) =>
					new ThemeStorageError({ operation: "read", cause }),
			});
			if (Result.isFailure(storage)) {
				onStorageErrorFn(storage.failure);
			} else if (event.storageArea === storage.success) {
				refreshStoredPreference();
			}
		}

		yield* Effect.acquireRelease(
			Effect.try({
				try: () => {
					mediaQuery.addEventListener(
						DOM_EVENT_CHANGE,
						handleSystemChange,
					);
				},
				catch: (cause) => new ThemeBrowserError({ cause }),
			}),
			() => {
				return Effect.sync(() => {
					Result.try(() => {
						mediaQuery.removeEventListener(
							DOM_EVENT_CHANGE,
							handleSystemChange,
						);
					});
				});
			},
		);

		yield* Effect.acquireRelease(
			Effect.try({
				try: () => {
					targetWindow.addEventListener(
						DOM_EVENT_STORAGE,
						handleStorage,
					);
				},
				catch: (cause) => new ThemeBrowserError({ cause }),
			}),
			() => {
				return Effect.sync(() => {
					Result.try(() => {
						targetWindow.removeEventListener(
							DOM_EVENT_STORAGE,
							handleStorage,
						);
					});
				});
			},
		);

		yield* Effect.acquireRelease(
			Effect.try({
				try: () => {
					targetWindow.addEventListener(
						DOM_EVENT_PAGESHOW,
						refreshStoredPreference,
					);
				},
				catch: (cause) => new ThemeBrowserError({ cause }),
			}),
			() => {
				return Effect.sync(() => {
					Result.try(() => {
						targetWindow.removeEventListener(
							DOM_EVENT_PAGESHOW,
							refreshStoredPreference,
						);
					});
				});
			},
		);

		if (Result.isFailure(initialPreference)) {
			onStorageErrorFn(initialPreference.failure);
		}

		return {
			getState: Effect.sync(() => current),
			getStateSync: () => current,
			setPreference: (preference) => {
				return Effect.suspend<
					void,
					ThemeStorageError | ThemeDisposedError,
					never
				>(() => {
					if (disposed) {
						return Effect.fail(new ThemeDisposedError());
					}
					const saved = Result.try({
						try: () => {
							targetWindow.localStorage.setItem(
								storageKey,
								preference,
							);
						},
						catch: (cause) => {
							return new ThemeStorageError({
								operation: "write",
								cause,
							});
						},
					});
					applyPreference(preference);
					return Result.isFailure(saved)
						? Effect.fail(saved.failure)
						: Effect.void;
				});
			},
			changes: Stream.fromPubSub(pubsub),
		};
	});
}

/**
 * Creates HTML-script-safe JavaScript text for an inline script before stylesheets.
 * The script reads local storage and applies root classes without writing storage.
 * Missing, invalid, or inaccessible storage uses the explicit default preference.
 * The application supplies the script element and its CSP authorization. Rust's
 * `primitives_rs::browser::theme::pre_paint_script` emits the same script.
 */
export function createThemePrePaintScript(config: ThemeConfig): string {
	function encodeScriptString(value: string): string {
		return JSON.stringify(value).replace(
			/[<>&\u2028\u2029]/gu,
			(character) =>
				`\\u${character.charCodeAt(0).toString(16).padStart(4, "0")}`,
		);
	}
	const light = encodeScriptString(THEME_PREFERENCE_LIGHT);
	const dark = encodeScriptString(THEME_PREFERENCE_DARK);
	const system = encodeScriptString(THEME_PREFERENCE_SYSTEM);
	const darkMediaQuery = encodeScriptString(THEME_DARK_MEDIA_QUERY);
	return `(function(){
const storageKey=${encodeScriptString(config.storageKey)};
let preference=${encodeScriptString(config.defaultPreference)};
try{const stored=window.localStorage.getItem(storageKey);if(stored===${light}||stored===${dark}||stored===${system})preference=stored;}catch{}
const resolved=preference===${system}?(window.matchMedia(${darkMediaQuery}).matches?${dark}:${light}):preference;
const classes=window.document.documentElement.classList;
classes.remove(${light},${dark},${system});classes.add(preference);if(preference===${system})classes.add(resolved);
})();`;
}
