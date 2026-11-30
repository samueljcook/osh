import type { ESTree } from "rolldown/utils";

export type ResolvedImport = {
	readonly id: string;
	readonly isClientEntry: boolean;
};

export type LexicalScope = {
	readonly kind: "module" | "function" | "block";
	readonly parent: LexicalScope | undefined;
	readonly bindings: Map<string, LexicalBinding>;
};

export type AnyIdentifier =
	| ESTree.IdentifierName
	| ESTree.IdentifierReference
	| ESTree.BindingIdentifier;

export type LexicalBinding =
	| { readonly kind: "import-namespace"; readonly source: string }
	| {
			readonly kind: "import-named";
			readonly source: string;
			readonly imported: string;
	  }
	| {
			readonly kind: "const";
			readonly declarator: ESTree.VariableDeclarator;
			readonly idNode: AnyIdentifier;
			readonly scope: LexicalScope;
	  }
	| { readonly kind: "other" };

type LocalExport = { readonly kind: "local"; readonly binding: LexicalBinding };
type ImportedExport =
	| { readonly kind: "namespace"; readonly source: string }
	| {
			readonly kind: "indirect";
			readonly source: string;
			readonly name: string;
	  };
type ExplicitExport =
	| ImportedExport
	| LocalExport
	| {
			readonly kind: "expression";
			readonly node: ESTree.Node;
			readonly scope: LexicalScope;
	  };

export type ModuleExports = {
	readonly exports: Map<string, ExplicitExport>;
	readonly starExports: Array<string>;
	readonly imports: ReadonlyMap<string, ResolvedImport>;
};

function readExportName(
	node: ESTree.IdentifierName | ESTree.StringLiteral,
): string {
	return node.type === "Identifier" ? node.name : node.value;
}

export function readBindingExport(
	binding: LexicalBinding,
): LocalExport | ImportedExport {
	switch (binding.kind) {
		case "import-namespace":
			return { kind: "namespace", source: binding.source };
		case "import-named":
			return {
				kind: "indirect",
				source: binding.source,
				name: binding.imported,
			};
		case "const":
		case "other":
			return { kind: "local", binding };
	}
}

export function collectPatternIdentifiers(
	pattern: ESTree.BindingPattern | ESTree.Node | null | undefined,
	out: Array<AnyIdentifier>,
): void {
	if (pattern === null || pattern === undefined) {
		return;
	}
	switch (pattern.type) {
		case "Identifier":
			out.push(pattern);
			return;
		case "ObjectPattern":
			for (const prop of pattern.properties) {
				if (prop.type === "RestElement") {
					collectPatternIdentifiers(prop.argument, out);
				} else {
					collectPatternIdentifiers(prop.value, out);
				}
			}
			return;
		case "ArrayPattern":
			for (const element of pattern.elements) {
				if (element !== null) {
					collectPatternIdentifiers(element, out);
				}
			}
			return;
		case "RestElement":
			collectPatternIdentifiers(pattern.argument, out);
			return;
		case "AssignmentPattern":
			collectPatternIdentifiers(pattern.left, out);
			return;
		default:
			return;
	}
}

export function readModuleExports(input: {
	readonly program: ESTree.Program;
	readonly moduleScope: LexicalScope;
	readonly module: ModuleExports;
	readonly sources: Set<string>;
}): void {
	const { module, moduleScope, sources } = input;
	function recordLocal(name: string) {
		const binding = moduleScope.bindings.get(name);
		if (binding !== undefined) {
			module.exports.set(name, readBindingExport(binding));
		}
	}
	for (const stmt of input.program.body) {
		if (stmt.type === "ExportDefaultDeclaration") {
			const declaration = stmt.declaration;
			if (
				(declaration.type === "FunctionDeclaration" ||
					declaration.type === "ClassDeclaration") &&
				declaration.id !== null
			) {
				recordLocal(declaration.id.name);
			} else {
				module.exports.set("default", {
					kind: "expression",
					node: declaration,
					scope: moduleScope,
				});
			}
		} else if (
			stmt.type === "ExportAllDeclaration" &&
			stmt.exportKind !== "type"
		) {
			sources.add(stmt.source.value);
			if (stmt.exported !== null) {
				module.exports.set(readExportName(stmt.exported), {
					kind: "namespace",
					source: stmt.source.value,
				});
			} else {
				module.starExports.push(stmt.source.value);
			}
		} else if (
			stmt.type === "ExportNamedDeclaration" &&
			stmt.exportKind !== "type"
		) {
			const source = stmt.source?.value;
			if (source !== undefined) {
				sources.add(source);
			}
			for (const specifier of stmt.specifiers) {
				if (specifier.exportKind === "type") {
					continue;
				}
				const exportedName = readExportName(specifier.exported);
				const localName = readExportName(specifier.local);
				if (source === undefined) {
					recordLocal(localName);
					const binding = moduleScope.bindings.get(localName);
					if (binding !== undefined) {
						module.exports.set(
							exportedName,
							readBindingExport(binding),
						);
					}
				} else {
					module.exports.set(exportedName, {
						kind: "indirect",
						source,
						name: localName,
					});
				}
			}
			const declaration = stmt.declaration;
			if (declaration !== null) {
				if (declaration.type === "VariableDeclaration") {
					const ids: Array<AnyIdentifier> = [];
					for (const decl of declaration.declarations) {
						collectPatternIdentifiers(decl.id, ids);
					}
					for (const id of ids) {
						recordLocal(id.name);
					}
				} else if (
					(declaration.type === "FunctionDeclaration" ||
						declaration.type === "ClassDeclaration") &&
					declaration.id !== null
				) {
					recordLocal(declaration.id.name);
				}
			}
		}
	}
}

type ExportTarget<M> =
	| { readonly kind: "assets"; readonly identity: string }
	| { readonly kind: "external"; readonly identity: string }
	| {
			readonly kind: "namespace";
			readonly identity: string;
			readonly source: ResolvedImport;
	  }
	| {
			readonly kind: "binding";
			readonly identity: LexicalBinding;
			readonly module: M;
	  }
	| {
			readonly kind: "expression";
			readonly identity: ESTree.Node;
			readonly scope: LexicalScope;
			readonly module: M;
	  };

/** Resolves a name to its original ESM binding. Distinct star exports can make a name ambiguous. */
export function findModuleExport<M extends ModuleExports>(input: {
	readonly modules: ReadonlyMap<string, M>;
	readonly source: ResolvedImport;
	readonly name: string;
}): ExportTarget<M> | undefined {
	const visited = new Set<string>();
	function resolve(
		source: ResolvedImport,
		name: string,
		viaStar: boolean,
	): ExportTarget<M> | "ambiguous" | undefined {
		if (source.isClientEntry && name === "staticPublicAssets") {
			return { kind: "assets", identity: source.id };
		}
		const module = input.modules.get(source.id);
		const key = JSON.stringify([source.id, name]);
		if (module === undefined) {
			// A named import identifies an external binding. A star export of
			// an unrecorded module does not tell us which names it exports.
			return viaStar ? undefined : { kind: "external", identity: key };
		}
		if (visited.has(key)) {
			return undefined;
		}
		visited.add(key);
		const explicit = module.exports.get(name);
		if (explicit !== undefined) {
			switch (explicit.kind) {
				case "local":
					return {
						kind: "binding",
						module,
						identity: explicit.binding,
					};
				case "expression":
					return {
						kind: "expression",
						module,
						identity: explicit.node,
						scope: explicit.scope,
					};
				case "namespace":
				case "indirect": {
					const imported = module.imports.get(explicit.source);
					if (imported === undefined) {
						return undefined;
					}
					return explicit.kind === "namespace"
						? {
								kind: "namespace",
								source: imported,
								identity: imported.id,
							}
						: resolve(imported, explicit.name, false);
				}
			}
		}
		if (name === "default") {
			return undefined;
		}
		let resolved: ExportTarget<M> | undefined;
		for (const specifier of module.starExports) {
			const imported = module.imports.get(specifier);
			if (imported === undefined) {
				continue;
			}
			const candidate = resolve(imported, name, true);
			if (candidate === undefined) {
				continue;
			}
			if (
				candidate === "ambiguous" ||
				(resolved !== undefined &&
					(candidate.kind !== resolved.kind ||
						candidate.identity !== resolved.identity))
			) {
				return "ambiguous";
			}
			resolved = candidate;
		}
		return resolved;
	}
	const target = resolve(input.source, input.name, false);
	return target === "ambiguous" ? undefined : target;
}
