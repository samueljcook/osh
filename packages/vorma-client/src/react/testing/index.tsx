/**
 * `@vorma/client/react/testing` provides React component testing helpers
 * (`VormaTestProvider` and `createVormaTestClient`) backed by a real scoped
 * `AtomRegistry` and React adapter context.
 * Applications importing this entry must declare `effect` 4.2 or later,
 * `@effect/atom-react` 4.2 or later, `react` 19 or later, and `@types/react`
 * 19 or later.
 */

import { RegistryContext } from "@effect/atom-react/RegistryContext";
import {
	useEffect,
	useMemo,
	type ComponentType,
	type ReactElement,
	type ReactNode,
} from "react";
import type {
	PageError,
	ViewDeclaredErrorOf,
	ViewPattern,
} from "../../engine/public-client.ts";
import {
	createVormaTestClient,
	type VormaTestCalls,
	type VormaTestClient,
	type VormaTestClientHandlers,
	type VormaTestClientOptions,
	type VormaTestNavCall,
	type VormaTestPageMatch,
	type VormaTestPrefetchCall,
	type VormaTestRenderFailure,
	type VormaTestStateSeed,
} from "../../testing/index.ts";
import {
	AdapterContext,
	type DefaultLinkProps,
	type ReactAdapterCtx,
	type ReactErrorComponent,
} from "../runtime.tsx";

function defaultTestErrorComponent(): ReactElement | null {
	return null;
}

/** Props accepted by `VormaTestProvider`. */
export type VormaTestProviderProps = {
	/** Pre-created `VormaTestClient`; mutually exclusive with `state` and `handlers`. */
	readonly client?: VormaTestClient;
	/** Initial state seed used to create an internal `VormaTestClient` when `client` is omitted. */
	readonly state?: VormaTestStateSeed;
	/** Optional operation overrides used to create an internal `VormaTestClient` when `client` is omitted. */
	readonly handlers?: VormaTestClientHandlers;
	/** Default link props supplied to every React `Link` inside this provider. */
	readonly defaultLinkProps?: DefaultLinkProps;
	/** Default error component supplied to the React adapter context. */
	readonly defaultErrorComponent?: ComponentType<{
		readonly error: PageError<ViewDeclaredErrorOf<ViewPattern>>;
	}>;
	/** React subtree rendered inside the Vorma React adapter and `AtomRegistry` providers. */
	readonly children?: ReactNode;
};

/**
 * Provides Vorma's `AtomRegistry` and React adapter context so that components
 * using `<Link>`, `useVormaClient`, `useLinkState`, `useUrlSync`, or Vorma
 * atoms render and interact in tests without booting a full browser client.
 */
export function VormaTestProvider(props: VormaTestProviderProps): ReactElement {
	if (
		props.client !== undefined &&
		(props.state !== undefined || props.handlers !== undefined)
	) {
		throw new Error(
			"Pass either `client` or `state`/`handlers` to VormaTestProvider, not both.",
		);
	}
	const fallbackEntry = useMemo(() => {
		if (props.client !== undefined) {
			return undefined;
		}
		return {
			client: createVormaTestClient({
				...(props.state === undefined ? {} : { state: props.state }),
				...(props.handlers === undefined
					? {}
					: { handlers: props.handlers }),
			}),
			pendingDispose: false,
		};
	}, [props.client, props.state, props.handlers]);

	useEffect(() => {
		if (fallbackEntry === undefined) {
			return;
		}
		// Cancel a StrictMode simulated-unmount microtask disposal when React remounts synchronously.
		fallbackEntry.pendingDispose = false;
		return () => {
			fallbackEntry.pendingDispose = true;
			queueMicrotask(() => {
				if (fallbackEntry.pendingDispose) {
					fallbackEntry.client.dispose();
				}
			});
		};
	}, [fallbackEntry]);

	const activeClient = props.client ?? fallbackEntry!.client;
	const adapterCtx = useMemo<ReactAdapterCtx>(() => {
		return {
			host: activeClient.host,
			defaultErrorComponent:
				(props.defaultErrorComponent as
					| ReactErrorComponent
					| undefined) ?? defaultTestErrorComponent,
			defaultLinkProps: props.defaultLinkProps,
		};
	}, [
		activeClient.host,
		props.defaultErrorComponent,
		props.defaultLinkProps,
	]);

	return (
		<RegistryContext.Provider value={activeClient.registry}>
			<AdapterContext.Provider value={adapterCtx}>
				{props.children}
			</AdapterContext.Provider>
		</RegistryContext.Provider>
	);
}

export {
	createVormaTestClient,
	type VormaTestCalls,
	type VormaTestClient,
	type VormaTestClientHandlers,
	type VormaTestClientOptions,
	type VormaTestNavCall,
	type VormaTestPageMatch,
	type VormaTestPrefetchCall,
	type VormaTestRenderFailure,
	type VormaTestStateSeed,
};
