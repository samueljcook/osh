import {
	Component,
	createContext,
	createElement,
	useCallback,
	useContext,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
	useSyncExternalStore,
} from "react";
import {
	createVdomAdapter,
	type VdomRuntime,
} from "../engine/adapter-shared/vdom-adapter.js";

export const reactVdomAdapter = createVdomAdapter({
	adapterName: "React",
	createElement: createElement as VdomRuntime["createElement"],
	Component: Component as unknown as VdomRuntime["Component"],
	createContext: createContext as unknown as VdomRuntime["createContext"],
	useContext: useContext as unknown as VdomRuntime["useContext"],
	useState,
	useEffect,
	useLayoutEffect,
	useRef,
	useMemo,
	useCallback,
	useSyncExternalStore,
});
